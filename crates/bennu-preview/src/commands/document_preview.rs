use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::task::Task;
use bennu_localization::tr;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tool_confinement::ToolAccess;

use self::office::{prepare_office_document_workspace, OfficePrograms};
use self::process::{
    run_document_tool_command, DocumentToolCommand, DocumentToolError, DocumentToolOutput,
};
use crate::document_preview::{
    document_preview_format_for_path, parse_pdfinfo_page_count, parse_pdfinfo_pages,
    DocumentPageRenderOutcome, DocumentPageRenderRequest, DocumentPageRenderResult,
    DocumentPrepareOutcome, DocumentPrepareRequest, DocumentPreviewFormat, DocumentPreviewMessage,
    DocumentPreviewWorkspace, DocumentScaleAxis, OfficeDocumentFormat, PreparedDocumentPreview,
};
use crate::preview_message::PreviewMessage;
use crate::unreadable::MediaSort;

const PDFINFO_TIMEOUT: Duration = Duration::from_secs(5);
const PDFTOPPM_TIMEOUT: Duration = Duration::from_secs(8);
const PDFINFO_STDOUT_LIMIT: usize = 2 * 1024 * 1024;
const PDFINFO_STDERR_LIMIT: usize = 16 * 1024;
const PDFTOPPM_STDERR_LIMIT: usize = 16 * 1024;
const PAGE_RENDER_CONCURRENCY: usize = 2;

static PAGE_RENDER_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

mod office;
mod page_ppm;
mod process;
mod text;

pub(crate) use text::{extract_document_text_command, DocumentTextRequest};

#[derive(Debug, Clone)]
struct PopplerPrograms {
    pdfinfo: PathBuf,
    pdftoppm: PathBuf,
}

impl Default for PopplerPrograms {
    fn default() -> Self {
        Self {
            pdfinfo: PathBuf::from("pdfinfo"),
            pdftoppm: PathBuf::from("pdftoppm"),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DocumentPrograms {
    poppler: PopplerPrograms,
    office: OfficePrograms,
}

/// PDF 有几页：只跑一次 `pdfinfo`，给信息面板用。没装 Poppler、读不了、被取消都是 `None`
/// （面板不显示这一行，不当错误）。
pub async fn pdf_page_count(path: PathBuf, cancellation: CancellationToken) -> Option<usize> {
    let output = run_poppler_command(
        &PopplerPrograms::default().pdfinfo,
        &path,
        &[path.clone().into_os_string()],
        "pdfinfo",
        PDFINFO_TIMEOUT,
        PDFINFO_STDOUT_LIMIT,
        PDFINFO_STDERR_LIMIT,
        &cancellation,
        None,
    )
    .await
    .ok()??;
    parse_pdfinfo_page_count(&output.stdout.bytes).ok()
}

pub(crate) fn prepare_document_command(request: DocumentPrepareRequest) -> Task<PreviewMessage> {
    Task::perform(prepare_document(request), |outcome| {
        PreviewMessage::DocumentPreview(DocumentPreviewMessage::Prepared(outcome))
    })
}

pub(crate) fn render_document_page_command(request: DocumentPageRenderRequest) -> Task<PreviewMessage> {
    Task::perform(render_document_page(request), |outcome| {
        PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageRendered(outcome))
    })
}

async fn prepare_document(request: DocumentPrepareRequest) -> DocumentPrepareOutcome {
    prepare_document_with_programs(request, DocumentPrograms::default()).await
}

async fn prepare_document_with_programs(
    request: DocumentPrepareRequest,
    programs: DocumentPrograms,
) -> DocumentPrepareOutcome {
    let key = request.key.clone();
    match prepare_document_inner(&request, &programs).await {
        Ok(Some(prepared)) => DocumentPrepareOutcome::Ready(prepared),
        Ok(None) => DocumentPrepareOutcome::Cancelled(key),
        Err(error) => DocumentPrepareOutcome::Failed(key, error),
    }
}

/// 在 prepare 异步体内解析文档格式：嗅探 %PDF 头识别 PDF（含自定义
/// 后缀的改名 PDF）；嗅探不中或读不到时按扩展名兜底（内置行为不变），
/// 自定义 Office 后缀交给 LibreOffice 内容自识别。格式是渲染器的
/// 内部实现细节，不再随请求跨层传递。
async fn detect_document_preview_format(request: &DocumentPrepareRequest) -> DocumentPreviewFormat {
    use tokio::io::AsyncReadExt;

    let fallback = || {
        document_preview_format_for_path(&request.key.source_path)
            .unwrap_or(DocumentPreviewFormat::Office(OfficeDocumentFormat::Docx))
    };
    let is_pdf = async {
        let mut file = tokio::fs::File::open(&request.key.source_path).await.ok()?;
        let mut header = [0u8; 5];
        let read = file.read(&mut header).await.ok()?;
        Some(header[..read] == *b"%PDF-")
    }
    .await;
    if is_pdf == Some(true) {
        DocumentPreviewFormat::Pdf
    } else {
        fallback()
    }
}

pub(super) async fn validate_document_source(
    request: &DocumentPrepareRequest,
    format: DocumentPreviewFormat,
) -> Result<Option<std::fs::Metadata>, String> {
    let metadata = tokio::select! {
        _ = request.cancellation.cancelled() => return Ok(None),
        metadata = tokio::fs::metadata(&request.key.source_path) => metadata,
    }
    .map_err(|error| match format {
        DocumentPreviewFormat::Pdf => tr!("Could not inspect PDF: %1", error),
        DocumentPreviewFormat::Office(_) => tr!("Could not inspect Office document: %1", error),
    })?;
    if !metadata.is_file() {
        return Err(match format {
            DocumentPreviewFormat::Pdf => tr!("PDF preview source is not a regular file"),
            DocumentPreviewFormat::Office(_) => tr!("Office preview source is not a regular file"),
        });
    }
    Ok(Some(metadata))
}

async fn prepare_document_inner(
    request: &DocumentPrepareRequest,
    programs: &DocumentPrograms,
) -> Result<Option<PreparedDocumentPreview>, String> {
    let format = detect_document_preview_format(request).await;
    if validate_document_source(request, format).await?.is_none() {
        return Ok(None);
    }

    let workspace = match format {
        DocumentPreviewFormat::Pdf => {
            DocumentPreviewWorkspace::for_pdf(request.key.source_path.clone())
        }
        DocumentPreviewFormat::Office(_) => {
            let Some(workspace) =
                prepare_office_document_workspace(request, format, &programs.office).await?
            else {
                return Ok(None);
            };
            workspace
        }
    };
    let workspace = Arc::new(workspace);

    let summary_arguments = vec![
        OsString::from("-box"),
        workspace.pdf_path().as_os_str().to_owned(),
    ];
    let summary_output = match run_poppler_command(
        &programs.poppler.pdfinfo,
        workspace.pdf_path(),
        &summary_arguments,
        "pdfinfo",
        PDFINFO_TIMEOUT,
        PDFINFO_STDOUT_LIMIT,
        PDFINFO_STDERR_LIMIT,
        &request.cancellation,
        None,
    )
    .await
    {
        Ok(Some(output)) => output,
        Ok(None) => return Ok(None),
        Err(error) => return Err(pdf_inspection_error(&request.key.source_path, error)),
    };
    let page_count = parse_pdfinfo_page_count(&summary_output.stdout.bytes)?;

    let page_arguments = vec![
        OsString::from("-f"),
        OsString::from("1"),
        OsString::from("-l"),
        OsString::from(page_count.to_string()),
        OsString::from("-box"),
        workspace.pdf_path().as_os_str().to_owned(),
    ];
    let Some(page_output) = run_poppler_command(
        &programs.poppler.pdfinfo,
        workspace.pdf_path(),
        &page_arguments,
        "pdfinfo",
        PDFINFO_TIMEOUT,
        PDFINFO_STDOUT_LIMIT,
        PDFINFO_STDERR_LIMIT,
        &request.cancellation,
        None,
    )
    .await
    .map_err(|error| pdf_inspection_error(&request.key.source_path, error))?
    else {
        return Ok(None);
    };
    let pages = parse_pdfinfo_pages(&page_output.stdout.bytes, page_count)?;

    Ok(Some(PreparedDocumentPreview {
        key: request.key.clone(),
        workspace,
        pages,
    }))
}

async fn render_document_page(request: DocumentPageRenderRequest) -> DocumentPageRenderOutcome {
    let key = request.key.clone();
    match render_document_page_inner(&request, &PopplerPrograms::default()).await {
        Ok(Some(result)) => DocumentPageRenderOutcome::Ready(result),
        Ok(None) => DocumentPageRenderOutcome::Cancelled(key),
        Err(DocumentToolError::NotFound) => {
            DocumentPageRenderOutcome::Failed(key, poppler_missing())
        }
        Err(other) => DocumentPageRenderOutcome::Failed(
            key,
            tr!("Could not render PDF page: %1", other.into_message()),
        ),
    }
}

/// 出错时 `Failed` 带的是给用户看的详情（Poppler 原话或本函数自己的检查）。
async fn render_document_page_inner(
    request: &DocumentPageRenderRequest,
    programs: &PopplerPrograms,
) -> Result<Option<DocumentPageRenderResult>, DocumentToolError> {
    let Some(_permit) = acquire_page_render_permit(request)
        .await
        .map_err(DocumentToolError::Failed)?
    else {
        return Ok(None);
    };
    let page_number = request.key.page_index + 1;
    let mut arguments = vec![
        OsString::from("-f"),
        OsString::from(page_number.to_string()),
        OsString::from("-l"),
        OsString::from(page_number.to_string()),
        OsString::from("-singlefile"),
        OsString::from("-cropbox"),
    ];
    match request.plan.scale_axis {
        DocumentScaleAxis::Width(width) => {
            arguments.extend([
                OsString::from("-scale-to-x"),
                OsString::from(width.to_string()),
                OsString::from("-scale-to-y"),
                OsString::from("-1"),
            ]);
        }
        DocumentScaleAxis::Height(height) => {
            arguments.extend([
                OsString::from("-scale-to-x"),
                OsString::from("-1"),
                OsString::from("-scale-to-y"),
                OsString::from(height.to_string()),
            ]);
        }
    }
    // 不给输出文件名：这一页以 PPM 写到标准输出，不落盘，主程序也不用解码 PNG。
    arguments.push(request.workspace.pdf_path().as_os_str().to_owned());

    let Some(output) = run_poppler_command(
        &programs.pdftoppm,
        request.workspace.pdf_path(),
        &arguments,
        "pdftoppm",
        PDFTOPPM_TIMEOUT,
        page_ppm::page_ppm_limit(&request.plan),
        PDFTOPPM_STDERR_LIMIT,
        &request.document_cancellation,
        Some(&request.render_cancellation),
    )
    .await?
    else {
        return Ok(None);
    };
    rendered_page(request, &output.stdout.bytes)
        .map(Some)
        .map_err(DocumentToolError::Failed)
}

async fn acquire_page_render_permit(
    request: &DocumentPageRenderRequest,
) -> Result<Option<OwnedSemaphorePermit>, String> {
    let semaphore = PAGE_RENDER_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(PAGE_RENDER_CONCURRENCY)))
        .clone();
    tokio::select! {
        _ = request.document_cancellation.cancelled() => Ok(None),
        _ = request.render_cancellation.cancelled() => Ok(None),
        permit = semaphore.acquire_owned() => permit
            .map(Some)
            .map_err(|_| tr!("PDF page renderer is unavailable")),
    }
}

fn rendered_page(
    request: &DocumentPageRenderRequest,
    ppm: &[u8],
) -> Result<DocumentPageRenderResult, String> {
    if ppm.is_empty() {
        return Err(tr!("Poppler drew nothing for this page"));
    }
    let page = page_ppm::parse_page_ppm(ppm, &request.plan).map_err(|error| match error {
        page_ppm::PagePpmError::Malformed(reason) => {
            tr!("Could not inspect rendered PDF page: %1", reason)
        }
        page_ppm::PagePpmError::OverBudget => {
            tr!("This page is too large to preview")
        }
    })?;
    let rgba_bytes = page.rgba.len() as u64;
    Ok(DocumentPageRenderResult {
        key: request.key.clone(),
        handle: crate::picture::Picture::from_rgba(page.width, page.height, page.rgba),
        width: page.width,
        height: page.height,
        rgba_bytes,
    })
}

// 参数即一次 poppler 子进程调用的完整配置（程序 + 限制 + 双取消源）
#[allow(clippy::too_many_arguments)]
/// `input` 是工具要读的那个 PDF：只给它读这一个。
async fn run_poppler_command(
    program: &Path,
    input: &Path,
    arguments: &[OsString],
    label: &str,
    timeout: Duration,
    stdout_limit: usize,
    stderr_limit: usize,
    document_cancellation: &CancellationToken,
    render_cancellation: Option<&CancellationToken>,
) -> Result<Option<DocumentToolOutput>, DocumentToolError> {
    let environment = [
        (OsString::from("LC_ALL"), OsString::from("C")),
        (OsString::from("LANG"), OsString::from("C")),
    ];
    run_document_tool_command(DocumentToolCommand {
        program,
        access: &ToolAccess::reading(input),
        arguments,
        environment: &environment,
        label,
        timeout,
        stdout_limit,
        stderr_limit,
        document_cancellation,
        render_cancellation,
    })
    .await
}

fn poppler_missing() -> String {
    tr!("PDF preview requires Poppler. Install the poppler package.")
}

/// 有用户密码的、坏了的，pdfinfo 都只是打不开，没有单独的退出码，从它的原话里认（跑它时界面语言定成英文）。认不出的
/// 原话接在后面。
fn pdf_inspection_error(pdf: &Path, error: DocumentToolError) -> String {
    const BROKEN: [&str; 4] = [
        "May not be a PDF file",
        "Couldn't find trailer dictionary",
        "Couldn't read xref table",
        "Document stream is empty",
    ];
    match error {
        DocumentToolError::NotFound => poppler_missing(),
        DocumentToolError::Failed(said) if said.contains("Incorrect password") => {
            let name = pdf.file_name().unwrap_or(pdf.as_os_str());
            tr!("“%1” needs a password", name.to_string_lossy())
        }
        DocumentToolError::Failed(said) if BROKEN.iter().any(|sign| said.contains(sign)) => {
            MediaSort::Pdf.broken(pdf, said)
        }
        other => tr!("Could not inspect PDF: %1", other.into_message()),
    }
}

#[cfg(test)]
#[path = "document_preview/tests.rs"]
mod tests;
