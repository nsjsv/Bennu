# ranger：在 foot 里跑，占用连 foot 一起算；画面由 foot 画，不比帧率和缩略图。
helpers='^$'
terminal=1
preview_step=Down
SCROLL_AT=0.3  # 三栏宽度 1:3:4，正中落在预览栏上
app_command() { cmd=(foot ranger "$1"); }
app_copy_all() { key v; wait_idle; input type yy >/dev/null; }
app_go_to() { input type ":cd $1" >/dev/null; key Return; }
app_paste() { input type pp; }
unset -f app_search  # 没有递归按名字搜，只有当前目录里过滤
