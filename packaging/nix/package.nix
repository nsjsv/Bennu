# Bennu 的 Nix 打包：仓库根目录的 flake.nix 用它。目录布局和 deb、rpm 一样走
# packaging/common/install-payload.sh，只是前缀从 /usr 换成 $out。
{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  acl,
  alsa-lib,
  dav1d,
  glib,
  libjpeg_turbo,
  libGL,
  libxkbcommon,
  vulkan-loader,
  wayland,
  libx11,
  libxcb,
  libxcursor,
  libxi,
  libxrandr,
  fontconfig,
  libnotify,
  libsecret,
  wl-clipboard,
  xdg-utils,
}:

let
  # 运行时才加载（dlopen）的库：写进主程序和文件选择窗口的库搜索路径。不用 LD_LIBRARY_PATH：
  # 它会传给 Bennu 起的每个程序（终端面板里的 shell、打开文件用的程序）。
  runtimeLibraries = [
    libGL
    libxkbcommon
    vulkan-loader
    wayland
    libx11
    libxcb
    libxcursor
    libxi
    libxrandr
  ];
  # 必需的外部命令。7z、ffmpeg、poppler、LibreOffice、git 是可选的，由用户自己装。
  runtimeTools = [
    fontconfig
    glib
    libnotify
    libsecret
    wl-clipboard
    xdg-utils
  ];
in
rustPlatform.buildRustPackage {
  pname = "bennu";
  version = (lib.importTOML ../../Cargo.toml).workspace.package.version;

  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../Cargo.lock
      ../../LICENSE
      ../../crates
      ../../vendor
      ../../packaging/common
      ../../packaging/linux
      ../../packaging/matugen
    ];
  };

  cargoLock.lockFile = ../../Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
  ];
  buildInputs = [
    acl
    alsa-lib
    dav1d
    glib
    libjpeg_turbo
  ];

  # nixpkgs 默认让 libsqlite3-sys、onig_sys 这类 crate 链系统的库。照别的安装包的做法编 crate 自带的
  # 源码：索引用的 SQLite（全文检索 FTS5）、语法高亮用的正则库在各个安装包里是同一份、同样的编译选项。
  dontCargoUseSystemLibs = true;

  # 解码进程单独构建：和主程序同一条命令会合并 image 的特性，主程序又链上 dav1d 等解码器。
  buildPhase = ''
    runHook preBuild
    cargo build -j "$NIX_BUILD_CORES" --release --offline --locked \
      -p app-ui -p file-search-daemon -p portal-backend -p bennu-confine
    cargo build -j "$NIX_BUILD_CORES" --release --offline --locked -p bennu-decoder
    runHook postBuild
  '';

  # 测试要显示服务和真实的外部工具，构建沙盒里跑不了；在仓库里跑。
  doCheck = false;

  installPhase = ''
    runHook preInstall
    bash packaging/common/install-payload.sh payload \
      target/release/app-ui \
      target/release/bennu-searchd \
      target/release/bennu-portal \
      target/release/bennu-decoder \
      target/release/bennu-confine
    mkdir -p $out
    cp -r payload/usr/. $out/
    substituteInPlace $out/share/dbus-1/services/io.github.nsjsv.Bennu.service \
      --replace-fail /usr/bin/bennu $out/bin/bennu
    substituteInPlace \
      $out/share/dbus-1/services/org.freedesktop.impl.portal.desktop.bennu.service \
      $out/lib/systemd/user/bennu-portal.service \
      --replace-fail /usr/bin/bennu-portal $out/bin/bennu-portal
    substituteInPlace $out/lib/systemd/user/bennu-search.service \
      --replace-fail /usr/lib/bennu/bennu-searchd $out/lib/bennu/bennu-searchd
    if grep -rn /usr/ $out/share/dbus-1 $out/lib/systemd; then
      echo "service files still point into /usr" >&2
      exit 1
    fi
    runHook postInstall
  '';

  # 在默认的整理（会删掉没用到的库路径）之后加：这些库是运行时才加载的，链接时看不出用到。
  postFixup = ''
    patchelf --add-rpath "${lib.makeLibraryPath runtimeLibraries}" \
      $out/bin/bennu $out/bin/bennu-portal
    for program in bennu bennu-portal; do
      wrapProgram $out/bin/$program --suffix PATH : "${lib.makeBinPath runtimeTools}"
    done
  '';

  meta = {
    description = "Multi-column file manager for Linux written in Rust";
    homepage = "https://github.com/nsjsv/Bennu";
    # 内置图标：Material Icon Theme（MIT）、Lucide（ISC）。
    license = with lib.licenses; [
      gpl3Plus
      mit
      isc
    ];
    mainProgram = "bennu";
    platforms = [ "x86_64-linux" ];
  };
}
