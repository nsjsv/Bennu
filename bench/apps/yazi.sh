# yazi：在 foot 里跑，占用连 foot 一起算；画面由 foot 画，不比帧率和缩略图。
helpers='^$'
terminal=1
preview_step=Down
app_command() { cmd=(foot yazi "$1"); }
app_copy_all() { key ctrl+a; wait_idle; key y; }
app_go_to() { key g; key space; wait_idle; input type "$1" >/dev/null; key Return; }
app_paste() { input key p; }
# s 用 fd 按名字递归搜。
app_search() {
    local typed
    key s
    wait_idle
    typed=$(input type "$1")
    key Return
    echo "$typed"
}
