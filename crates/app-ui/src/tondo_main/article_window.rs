//! 就地改 Markdown 的窗口：在预览窗口里点「编辑」，那个窗口不关、编号照旧，换成它；从右键菜单、别的程序（`--edit`）来的
//! 自己开一个。文章、撤销、存没存都记在这里，预览的状态机不管：换了选中项、按空格看别的文件、关了主窗口，没存的字都在。
//!
//! 存是只换改到的字节、先写好一整份再换上去（`bennu_preview::text_editing`）；别处改过它就先问，不盖掉。

use std::future::Future;
use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_preview::article_links::{written_files, LinkFailure, LinkTarget};
use bennu_preview::article_pictures::article_pictures;
use bennu_preview::text_document::{SearchDirection, SearchQuery};
use bennu_preview::text_editing::{ChangeElsewhere, EditableText, OnDisk, SaveProblem};
use bennu_preview::text_view::{TextViewChange, TextViewSettings};
use bennu_preview::tondo_panel::RENDERED_SWITCH_HEIGHT;
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::WindowControlSide;
use bennu_tondo::window_controls::window_controls;
use futures::channel::oneshot;
use futures::StreamExt;
use tondo::{Activation, Key, KeyInput};
use tondo_ui::markdown::{markdown_editor, Draft, Pictures, ReadingPlace};
use tondo_ui::{
    button, column, container, dialog, fill, gestures, icon, paragraph, reveal, scroll, swap, text,
    tooltip, unfold, Align, Corner, Edges, Element, Tone, Wheel, Window, WindowId, WindowState,
};

use super::dialogs::{framed, hint};
use super::preview_window::{header_bar, HEADER_GAP};
use super::MainShell;
use crate::commands::open_article_link;
use crate::model::{BrowserLocation, Message};

const MIN_SIZE: (u32, u32) = (420, 308);
/// 不是从预览窗口换过来的开多大。
const SIZE: (u32, u32) = (860, 720);
const DIALOG_WIDTH: f32 = 440.0;
/// 文章四周留多少：和预览里渲染好的一样。
const PAGE_PADDING: Edges = Edges::symmetric(12.0, 16.0);

pub(super) struct Article {
    window: WindowId,
    path: PathBuf,
    draft: Draft,
    place: ReadingPlace,
    pictures: Pictures,
    /// 文章上面再空多少：从预览窗口换过来的，空出原来切换渲染、原文的那一条，字不挪地方。
    room_above: f32,
    view: TextViewSettings,
    on_disk: OnDisk,
    /// 盘上的是第几次改的（[`Draft::revision`]）。
    saved: u64,
    /// 正在往盘上写的是第几次改的。
    writing: Option<u64>,
    /// 写着的时候又要存：写完再来一次。
    save_again: Option<Saving>,
    /// 顶上那一条说的：没存成，或者别处动过它。
    problem: Option<SaveProblem>,
    /// 点了的链接打不开。
    link_failure: LinkFailure,
    leaving: Leaving,
    /// 开着的查找，和要找什么（关了再开还是它）。
    finding: Option<Finding>,
    sought: SearchQuery,
    size: (u32, u32),
    state: WindowState,
    activation: Option<Activation>,
}

/// 盘上那份在别处动过，存的时候怎么办。写着的时候要了两种，听后面这种。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Saving {
    /// 不写，问。
    Asking,
    /// 盖掉。
    Anyway,
}

/// 要关窗口走到了哪一步。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    Staying,
    /// 有没存的，在问。
    Asking,
    /// 存完就关。
    OnceSaved,
}

impl Article {
    fn new(
        window: WindowId,
        path: PathBuf,
        draft: Draft,
        pictures: Pictures,
        on_disk: OnDisk,
        view: TextViewSettings,
    ) -> Self {
        Self {
            window,
            path,
            saved: draft.revision(),
            draft,
            place: ReadingPlace::default(),
            pictures,
            room_above: 0.0,
            view,
            on_disk,
            writing: None,
            save_again: None,
            problem: None,
            link_failure: LinkFailure::default(),
            leaving: Leaving::Staying,
            finding: None,
            sought: SearchQuery::default(),
            size: SIZE,
            state: WindowState::default(),
            activation: None,
        }
    }

    pub(super) fn window_id(&self) -> WindowId {
        self.window
    }

    fn unsaved(&self) -> bool {
        self.draft.revision() != self.saved
    }

    /// 盘上还是 `known` 的时候派出去的活，做完时这里已经又往上写了。
    fn written_since(&self, known: &OnDisk) -> bool {
        self.writing.is_some() || self.on_disk != *known
    }

    fn name(&self) -> String {
        let name = self.path.file_name().expect("打开的是文件，不是根目录");
        name.to_string_lossy().into_owned()
    }

    pub(super) fn window(&self, shell: &MainShell) -> Window {
        let title = match self.unsaved() {
            true => format!("• {}", self.name()),
            false => self.name(),
        };
        let mut window = Window::new(self.window, title)
            .size(self.size.0, self.size.1)
            .min_size(MIN_SIZE.0, MIN_SIZE.1)
            .backdrop(shell.browser.user_config().window_transparency.backdrop());
        window.icon = shell.browser.window_icon();
        window.activation = self.activation.clone();
        window
    }
}

fn zoom(view: TextViewSettings) -> f32 {
    f32::from(view.zoom_percent) / 100.0
}

pub(super) fn view(shell: &MainShell, article: &Article) -> Element<MainShell> {
    let (window, path) = (article.window, article.path.clone());
    let mut editor = markdown_editor(&article.draft)
        .place(&article.place)
        .pictures(&article.pictures)
        .zoom(zoom(article.view))
        .on_link(move |shell: &mut MainShell, link| shell.follow_article_link(window, link))
        .write_files(move |files| written_files(&path, files))
        .keep_focus();
    if !article.unsaved() || article.finding.is_some() {
        // 改头一下时标出没存，开着查找时匹配跟着换；别的时候不用每打一个字整个界面重新描述一遍。
        editor = editor.on_edit(move |shell: &mut MainShell| shell.article(window).look_again());
    }
    if let Some(marked) = article.marked() {
        editor = editor.marked(marked);
    }
    let page = scroll(editor.margins(Edges {
        top: PAGE_PADDING.top + article.room_above,
        ..PAGE_PADDING
    }));
    let page =
        gestures(page)
            .wheel_needs_ctrl()
            .on_wheel(move |shell: &mut MainShell, wheel, _, _| {
                let (Wheel::Steps(turned) | Wheel::Distance(turned)) = wheel;
                let change = match turned > 0.0 {
                    true => TextViewChange::ZoomIn,
                    false => TextViewChange::ZoomOut,
                };
                shell.zoom_article(window, change);
            });
    let page = container(page)
        .named(article.name())
        .width(fill())
        .height(fill());
    let above = column![
        unfold(problem_notice(shell, article)),
        unfold(article_find::bar(shell, article)),
    ];
    let sheet = container(column![above, page])
        .background(Tone::Sheet)
        .width(fill())
        .height(fill());
    let link_failure = article.link_failure.toast(move |shell: &mut MainShell| {
        shell.article(window).link_failure.hide();
    });
    column![
        leaving_dialog(article),
        header(shell, article),
        sheet,
        link_failure,
    ]
    .into()
}

/// 两头是窗口按钮，正中是文件名；有没存的时名字前面多一点，右边滑出「保存」。
fn header(shell: &MainShell, article: &Article) -> Element<MainShell> {
    let window = article.window;
    let config = &shell.browser.user_config().window_controls;
    let controls = |side| window_controls(config, side, article.state, HEADER_GAP);
    let left = controls(WindowControlSide::Left).into_iter().collect();
    let dot = (article.unsaved()).then(|| text("•").tone(Tone::Accent).into());
    let title = tondo_ui::row![reveal(dot), text(article.name()).elide_middle()]
        .gap(4.0)
        .align(Align::Center);
    let save = (article.unsaved()).then(|| {
        let save = button(tr!("Save"))
            .primary()
            .on_press(move |shell: &mut MainShell| shell.save_article(window, Saving::Asking));
        tooltip(save, tr!("Save (Ctrl+S)")).into()
    });
    let mut right = vec![reveal(save).into()];
    right.extend(controls(WindowControlSide::Right));
    header_bar(left, title, right)
}

fn problem_notice(shell: &MainShell, article: &Article) -> Option<Element<MainShell>> {
    let window = article.window;
    let save_anyway = || {
        button(tr!("Save Anyway"))
            .plain()
            .on_press(move |shell: &mut MainShell| shell.save_article(window, Saving::Anyway))
            .into()
    };
    let reload = || {
        button(tr!("Reload"))
            .plain()
            .on_press(move |shell: &mut MainShell| shell.reload_article(window))
            .into()
    };
    let (words, answers) = match article.problem.as_ref()? {
        SaveProblem::Elsewhere(ChangeElsewhere::Rewritten) => (
            tr!("Another program has changed this file. Saving now would overwrite its changes."),
            vec![reload(), save_anyway()],
        ),
        SaveProblem::Elsewhere(ChangeElsewhere::Gone) => (
            tr!("This file has been moved or deleted. Saving now would create it again."),
            vec![save_anyway()],
        ),
        SaveProblem::Failed(reason) => (reason.clone(), Vec::new()),
    };
    Some(notice(shell, words, answers))
}

/// 内容上面的一条：说一件不对的事，后面是能怎么办。换了一件时淡过去。
pub(super) fn notice(
    shell: &MainShell,
    words: String,
    answers: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let warning = icon(shell.pictures.symbol(IconSymbol::TriangleAlert)).tone(Tone::Danger);
    let mut parts = vec![
        Element::from(warning),
        paragraph(words.clone()).width(fill()).into(),
    ];
    parts.extend(answers);
    let line = tondo_ui::row(parts).gap(8.0).align(Align::Center);
    let bar = container(line.width(fill()))
        .padding(Edges::symmetric(6.0, 10.0))
        .background(Tone::DangerSoft)
        .corner(Corner::Control)
        .width(fill());
    let bar = container(bar).padding(Edges::symmetric(8.0, 8.0));
    swap(Element::from(bar).key(words)).into()
}

/// 有没存的就关窗口时问。
fn leaving_dialog(article: &Article) -> Element<MainShell> {
    if article.leaving != Leaving::Asking {
        return dialog(None).into();
    }
    let window = article.window;
    let lose = button(tr!("Don't Save"))
        .danger()
        .on_press(move |shell: &mut MainShell| shell.drop_article(window));
    let stay = move |shell: &mut MainShell| shell.article(window).leaving = Leaving::Staying;
    let save = move |shell: &mut MainShell| {
        shell.article(window).leaving = Leaving::OnceSaved;
        shell.save_article(window, Saving::Asking);
    };
    let content = framed(
        tr!("Save changes to “%1”?", article.name()),
        None,
        vec![hint(tr!(
            "Your changes will be lost if you don't save them."
        ))],
        vec![
            lose.into(),
            button(tr!("Cancel")).plain().on_press(stay).into(),
            button(tr!("Save")).primary().on_press(save).into(),
        ],
    );
    dialog(Some(content))
        .width(DIALOG_WIDTH)
        .on_dismiss(stay)
        .on_confirm(save)
        .into()
}

impl MainShell {
    pub(super) fn shows_article(&self, window: WindowId) -> bool {
        self.articles.iter().any(|article| article.window == window)
    }

    /// 窗口 `window` 里那篇：窗口、它的按钮和键在，它就在。
    fn article(&mut self, window: WindowId) -> &mut Article {
        let mut articles = self.articles.iter_mut();
        articles
            .find(|article| article.window == window)
            .expect("这篇的窗口还开着")
    }

    /// 后台的活做完时窗口可能已经关了。
    fn article_if_open(&mut self, window: WindowId) -> Option<&mut Article> {
        let mut articles = self.articles.iter_mut();
        articles.find(|article| article.window == window)
    }

    /// 后台做 `work`，做完在界面线程上交给 `then`。
    fn after<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut MainShell, T) + Send + 'static,
    ) {
        let handle = self.handle.clone().expect("窗口开着就有句柄");
        self.executor.spawn(async move {
            let outcome = work.await;
            handle.update(move |shell| then(shell, outcome));
        });
    }

    /// 窗口 `window` 里那篇的图往后由它供，`earlier` 里有的先接着显示。
    fn supply_pictures(&self, window: WindowId, path: &Path, earlier: &Pictures) -> Pictures {
        let (fetch, loaded) = article_pictures(path);
        let handle = self.handle.clone().expect("窗口开着就有句柄");
        self.executor.spawn(loaded.for_each(move |loaded| {
            handle.update(move |shell: &mut MainShell| {
                if let Some(article) = shell.article_if_open(window) {
                    article.pictures.put(&loaded.wanted, loaded.answer);
                }
            });
            std::future::ready(())
        }));
        earlier.carried_on(fetch)
    }

    /// 预览窗口里看着的能不能就地改。回收站里的不行：放回去的该是删的时候那样。
    pub(super) fn previewed_article_is_editable(&self) -> bool {
        let engine = &self.browser.preview_engine;
        engine.preview_window.is_some()
            && engine.markdown_to_edit().is_some()
            && !matches!(self.browser.tab().location, BrowserLocation::Trash)
    }

    /// 预览窗口里点了「编辑」：整篇读出来。这个文件已经在改，就把那个窗口提到前面。
    pub(super) fn edit_previewed_article(&mut self) {
        let Some(article) = self.browser.preview_engine.markdown_to_edit() else {
            return;
        };
        let path = article.path().to_path_buf();
        let read = article.read();
        if self.raise_article(&path, None) {
            return;
        }
        self.after(read, move |shell, read| match read {
            Ok(text) => shell.turn_preview_into_editor(text),
            Err(reason) => shell.preview_window.refuse_editing(path, reason),
        });
    }

    /// 读好了：预览到此为止（内容照关窗口那样还给停靠栏），窗口留着给编辑器。读的时候窗口关了、换了文件就算了。
    fn turn_preview_into_editor(&mut self, read: EditableText) {
        let engine = &self.browser.preview_engine;
        let (Some(window), Some(article)) = (engine.preview_window, engine.markdown_to_edit())
        else {
            return;
        };
        if article.path() != read.path {
            return;
        }
        let view = self.browser.user_config().text_preview_view;
        let draft = Draft::of(read.text).starting_at(article.place());
        let place = article.place().lowered(RENDERED_SWITCH_HEIGHT / zoom(view));
        let pictures = self.supply_pictures(window.number(), &read.path, article.pictures());
        let size = super::preview_window::size(engine);
        let state = self.preview_window.state;
        self.preview_window_closed();
        let mut article = Article::new(
            window.number(),
            read.path,
            draft,
            pictures,
            read.on_disk,
            view,
        );
        article.place = place;
        article.room_above = RENDERED_SWITCH_HEIGHT;
        article.size = size;
        article.state = state;
        self.articles.push(article);
        self.dispatch(Message::ArticleOpened);
    }

    /// `path` 已经在改：把它的窗口提到前面。
    fn raise_article(&mut self, path: &Path, token: Option<String>) -> bool {
        let mut articles = self.articles.iter_mut();
        let Some(open) = articles.find(|article| article.path == path) else {
            return false;
        };
        open.activation = Some(Activation::new(token));
        true
    }

    /// 各开一个窗口，读好了才出来。状态机已经把它们都算作开着的了：没开成的要说一声少了一个。
    pub(super) fn open_articles(&mut self, paths: Vec<PathBuf>, mut token: Option<String>) {
        for path in paths {
            let token = token.take();
            self.after(EditableText::open(path.clone()), move |shell, read| {
                // 读的时候也可能从别处开了它。
                if shell.raise_article(&path, token.clone()) {
                    shell.dispatch(Message::ArticleClosed);
                    return;
                }
                match read {
                    Ok(read) => shell.show_article(read, token),
                    Err(reason) => shell.dispatch(Message::ArticleRefused(path, reason)),
                }
            });
        }
    }

    fn show_article(&mut self, read: EditableText, token: Option<String>) {
        let window = bennu_ui_types::window::Id::unique().number();
        let view = self.browser.user_config().text_preview_view;
        let draft = Draft::of(read.text);
        let pictures = self.supply_pictures(window, &read.path, &Pictures::default());
        let mut article = Article::new(window, read.path, draft, pictures, read.on_disk, view);
        article.activation = token.map(|token| Activation::new(Some(token)));
        self.articles.push(article);
    }

    /// 一次只写一份：两次叠着写，盘上留下的不一定是后一次的。
    fn save_article(&mut self, window: WindowId, saving: Saving) {
        let article = self.article(window);
        if article.writing.is_some() {
            article.save_again = article.save_again.max(Some(saving));
        } else if saving == Saving::Anyway || article.unsaved() {
            self.write_article(window, saving);
        }
    }

    fn write_article(&mut self, window: WindowId, saving: Saving) {
        let article = self.article(window);
        article.writing = Some(article.draft.revision());
        let (on_disk, path) = (article.on_disk.clone(), article.path.clone());
        let text = article.draft.text();
        let work = async move {
            match saving {
                Saving::Asking => on_disk.save(path, text).await,
                Saving::Anyway => on_disk.overwrite(path, text).await,
            }
        };
        self.after(work, move |shell, outcome| {
            shell.article_written(window, outcome);
        });
    }

    fn article_written(&mut self, window: WindowId, outcome: Result<OnDisk, SaveProblem>) {
        let Some(article) = self.article_if_open(window) else {
            return;
        };
        let written = article.writing.take().expect("写着的才会写完");
        let again = article.save_again.take();
        match (outcome, again) {
            (Ok(on_disk), _) => {
                article.on_disk = on_disk;
                article.saved = written;
                article.problem = None;
            }
            // 要问的已经答了。
            (Err(SaveProblem::Elsewhere(_)), Some(Saving::Anyway)) => {
                return self.write_article(window, Saving::Anyway);
            }
            (Err(problem), _) => {
                article.problem = Some(problem);
                article.leaving = Leaving::Staying;
                return;
            }
        }
        let leaving = article.leaving;
        match again.filter(|_| article.unsaved()) {
            Some(saving) => self.save_article(window, saving),
            None if leaving == Leaving::OnceSaved => self.leave_article(window),
            None => {}
        }
    }

    /// 要关窗口：都存了就关，正在存的等存完，有没存的先问。
    pub(super) fn leave_article(&mut self, window: WindowId) {
        let article = self.article(window);
        if article.draft.revision() != article.writing.unwrap_or(article.saved) {
            article.leaving = Leaving::Asking;
        } else if article.writing.is_some() {
            article.leaving = Leaving::OnceSaved;
        } else {
            self.drop_article(window);
        }
    }

    fn drop_article(&mut self, window: WindowId) {
        self.articles.retain(|article| article.window != window);
        self.dispatch(Message::ArticleClosed);
    }

    /// 回到这个窗口时看一眼：别处改过它、这里又没有没存的，就换成新的；有没存的说一声。
    pub(super) fn article_window_state(&mut self, window: WindowId, state: WindowState) {
        let article = self.article(window);
        let came_back = state.active && !article.state.active;
        article.state = state;
        if !came_back || article.writing.is_some() {
            return;
        }
        let known = article.on_disk.clone();
        let look = known.clone().changed_elsewhere(article.path.clone());
        self.after(look, move |shell, changed| {
            let Some(article) = shell.article_if_open(window) else {
                return;
            };
            if article.written_since(&known) {
                // 存的时候自己会比。
                return;
            }
            match changed {
                Ok(None) => {
                    if matches!(article.problem, Some(SaveProblem::Elsewhere(_))) {
                        article.problem = None;
                    }
                }
                Ok(Some(ChangeElsewhere::Rewritten)) if !article.unsaved() => {
                    shell.reload_article(window);
                }
                Ok(Some(change)) => article.problem = Some(SaveProblem::Elsewhere(change)),
                Err(reason) => article.problem = Some(SaveProblem::Failed(reason)),
            }
        });
    }

    /// 换成盘上那份。没存的改动撤销得回来。
    fn reload_article(&mut self, window: WindowId) {
        let article = self.article(window);
        let revision = article.draft.revision();
        let known = article.on_disk.clone();
        let read = EditableText::read_again(article.path.clone(), known.clone());
        self.after(read, move |shell, read| {
            let Some(article) = shell.article_if_open(window) else {
                return;
            };
            if article.written_since(&known) {
                // 又说要存这里的：读到的不要了。
                return;
            }
            article.problem = match read {
                Ok(_) if article.draft.revision() != revision => {
                    // 读的时候又打了字：不冲掉。
                    Some(SaveProblem::Elsewhere(ChangeElsewhere::Rewritten))
                }
                Ok(read) => {
                    article.draft.rewrite(read.text);
                    article.look_again();
                    article.saved = article.draft.revision();
                    article.on_disk = read.on_disk;
                    None
                }
                Err(reason) => Some(SaveProblem::Failed(reason)),
            };
        });
    }

    /// 点了文章里的链接。
    fn follow_article_link(&mut self, window: WindowId, link: &str) {
        let find = LinkTarget::find(self.article(window).path.clone(), link.into());
        let (reply, token) = oneshot::channel();
        self.launch_tokens.ask(reply);
        let open = async { open_article_link(find.await?, token.await.ok().flatten()).await };
        self.after(open, move |shell, opened| match opened {
            Ok(Some(place)) => shell.dispatch(Message::DesktopActivationReceived(place)),
            Ok(None) => {}
            Err(reason) => {
                // 窗口关了就不说了。
                if let Some(article) = shell.article_if_open(window) {
                    article.link_failure.tell(reason);
                }
            }
        });
    }

    fn zoom_article(&mut self, window: WindowId, change: TextViewChange) {
        let article = self.article(window);
        article.view = article.view.apply(change);
    }

    pub(super) fn article_key(&mut self, window: WindowId, key: &KeyInput) -> bool {
        let held = key.modifiers;
        let article = self.article(window);
        match (key.key, held.shift) {
            (Key::Function(3), true) => article.step_search(SearchDirection::Backward),
            (Key::Function(3), false) => article.step_search(SearchDirection::Forward),
            (Key::Escape, _) if article.finding.is_some() => article.close_search(),
            _ => return self.article_command(window, key),
        }
        true
    }

    fn article_command(&mut self, window: WindowId, key: &KeyInput) -> bool {
        let held = key.modifiers;
        if !held.ctrl || held.alt || held.logo {
            return false;
        }
        match key.text.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("s") => self.save_article(window, Saving::Asking),
            Some("w") => self.leave_article(window),
            Some("f") => self.article(window).open_search(),
            Some("=" | "+") => self.zoom_article(window, TextViewChange::ZoomIn),
            Some("-" | "_") => self.zoom_article(window, TextViewChange::ZoomOut),
            Some("0") => self.zoom_article(window, TextViewChange::ZoomReset),
            _ => return false,
        }
        true
    }
}

#[path = "article_find.rs"]
mod article_find;

use article_find::Finding;

#[cfg(test)]
#[path = "article_window_tests.rs"]
mod tests;
