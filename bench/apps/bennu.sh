# Bennu：发布包里的 bennu 和索引服务 bennu-searchd。服务按 README 推荐的方式开着，占用算 Bennu 的。
helpers='^(gvfsd|gvfs-)'
services='^bennu-searchd$'
skip_folders=1  # 目录开头是文件夹，预览从文件开始
app_command() { cmd=(bennu "$1"); }
app_start_services() { /usr/lib/bennu/bennu-searchd > /tmp/bennu-searchd.log 2>&1 & }
app_configure() {  # 热身建好设置库后改视图
    python3 - "$XDG_DATA_HOME/bennu/state.sqlite" "$VIEW" <<'PY'
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
for key, payload in db.execute("select preference_key, payload_json from user_preferences").fetchall():
    data = json.loads(payload)
    if isinstance(data, dict) and "browser_view_mode" in data:
        data["browser_view_mode"] = sys.argv[2]
        db.execute("update user_preferences set payload_json=? where preference_key=?", (json.dumps(data), key))
db.commit()
PY
}
# 右侧预览栏，和别家的窗口内预览栏对等；空格开的独立预览窗口一失焦就关。
app_preview_open() { key Down; sleep 0.5; key alt+p; }
app_preview_close() { key alt+p; }
