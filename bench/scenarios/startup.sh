# 启动计时：打开 /corpus/目录，连续启动 次数 次；冷=1 时每轮前把程序用到的文件和目录从页缓存里清掉。
# 参数：目录 视图 次数 冷(0|1)
VIEW=$2
measure() {
    app_command "/corpus/$1"
    python3 "$BENCH_LIB/startup.py" "$out/startup.tsv" "$3" "$4" "$(extra_pattern)" "$helpers" "/corpus/$1" -- "${cmd[@]}"
}
