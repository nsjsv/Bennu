//! 文件选择窗口（别的软件弹出的选文件 / 另存为）。

pub(super) const ENTRIES: &[(&str, &str)] = &[
    // 窗口标题与按钮
    ("File Chooser - Bennu", "Bennu 文件选择"),
    ("Choose a File", "选择文件"),
    ("Choose a Folder", "选择文件夹"),
    ("Save As", "另存为"),
    ("Overwrite", "覆盖"),
    // 内容区
    ("Reading the folder...", "正在读取文件夹..."),
    ("Could not open this folder", "打不开这个文件夹"),
    ("Search failed", "搜索失败"),
    ("Open in Bennu", "Bennu 里开着的"),
    ("Shrink large images", "缩小大图片"),
    (
        "Images longer than %1 pixels are handed over as smaller copies; the originals stay as they are",
        "长边超过 %1 像素的图片交出去的是缩小的副本，原图不动",
    ),
    ("Could not shrink %1: %2", "没能缩小 %1：%2"),
    ("Receive from Phone", "从手机接收"),
    ("Getting ready...", "正在准备..."),
    ("Start Again", "重新开始"),
    ("Try another address", "换一个地址"),
    (
        "Scan with the phone, then pick the files to send on the page that opens",
        "用手机扫码，在打开的网页里选要发过来的文件",
    ),
    (
        "The phone has to be on the same network as this computer",
        "手机要和这台电脑连着同一个网络",
    ),
    ("Receiving from the phone: %1 of %2", "正在从手机接收：%1 / %2"),
    (
        "Sending with the LocalSend app to “%1” works too",
        "也可以用手机上的 LocalSend 发给「%1」",
    ),
    ("Could not start receiving: %1", "没能开始接收：%1"),
    (
        "No phone sent anything for 10 minutes, so receiving stopped",
        "10 分钟没有手机发来东西，已经停止接收",
    ),
    ("This computer has no network address", "这台电脑没有连上网络"),
    ("%1 files from the phone did not arrive", "手机发来的 %1 个文件没收到"),
    // 覆盖确认
    (
        "“%1” already exists. Overwrite it?",
        "“%1” 已存在，确认覆盖？",
    ),
    (
        "%1 files already exist. Overwrite them?",
        "%1 个文件已存在，确认覆盖？",
    ),
    ("Choose Another Name", "换个名字"),
    // 存不进去
    ("There is no folder “%1”", "没有“%1”这个文件夹"),
    ("Cannot save here: %1", "存不到这里：%1"),
    // 格式不符时自动转换
    (
        "Selected files will be converted to %1 first",
        "选中的文件会先转成 %1",
    ),
    ("Preparing %1 of %2...", "正在处理 %1/%2..."),
    // 交出去的照片去掉拍摄地点
    ("Remove the photo location", "去掉照片的拍摄地点"),
    (
        "Could not remove the location from %1: %2",
        "没能去掉 %1 的拍摄地点：%2",
    ),
    ("Could not convert %1: %2", "没能转换 %1：%2"),
    // 搜索框旁的内容开关
    // Ctrl+V 粘贴截图、复制来的文件
    (
        "To paste an image, open a folder in a window that picks files",
        "粘贴图片要在选文件的窗口里、进到一个文件夹再粘贴",
    ),
    (
        "The clipboard has no image or files",
        "剪贴板里没有图片或文件",
    ),
    (
        "Could not read the clipboard: %1",
        "没能读剪贴板：%1",
    ),
    (
        "Could not save the pasted image: %1",
        "没能存下粘贴的图片：%1",
    ),
];
