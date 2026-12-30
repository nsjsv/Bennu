# Thunar：图片预览栏打开；缩略图由 tumblerd 生成。
helpers='^(gvfsd|gvfs-|tumblerd|xfconfd)'
app_command() { cmd=(thunar "$1"); }
app_configure() {
    xfconf-query -c thunar -p /last-view -n -t string -s "$([ "$VIEW" = icons ] && echo ThunarIconView || echo ThunarDetailsView)"
    xfconf-query -c thunar -p /last-image-preview-visible -n -t bool -s true
}
SCROLL_SPEED=316  # 见 common.sh
