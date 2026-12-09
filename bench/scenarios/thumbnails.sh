# 缩略图：冷缓存、没有缩略图缓存时打开 3000 个混合文件的图标视图，到程序和它的后台都忙完用了多久、多少 CPU，
# 生成了几张缩略图（有的程序跳过大图或只做看得见的，数量不一样要一起看）。
# 参数：目录
VIEW=icons
measure() {
    local dir=/corpus/$1
    app_command "$dir"
    python3 "$BENCH_LIB/evict.py" "$dir"
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2>&1 &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/settle.py" 3 600 > "$out/settle.txt"
    # 文件名留着：freedesktop 的缩略图按原文件 URI 的 MD5 命名，出报告时能反推每家给哪些文件做了缩略图。
    find "$XDG_CACHE_HOME" -type f \( -name '*.png' -o -name '*.jpg' -o -name '*.webp' \) \
        -not -path '*shader*' -printf '%P\n' > "$out/thumbnail-files.txt"
    wc -l < "$out/thumbnail-files.txt" > "$out/thumbnail-count.txt"
    grim "$out/final.png"
    stop_app "$pid"
}
