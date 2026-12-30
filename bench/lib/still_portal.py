#!/usr/bin/env python3
# 门户的一个小后端，只报「用户要减少动画」（org.freedesktop.appearance reduced-motion = 1）。容器里只有 GTK 的门户后端，
# 它不报这个标准设置；真桌面上由桌面自己的后端报。别的设置照旧由 GTK 的后端报，门户把两家的合在一起。
# 由 common.sh 的 turn_off_animations 放进 services 组里起。
import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

NAME = "org.freedesktop.impl.portal.desktop.still"
INTERFACE = Gio.DBusNodeInfo.new_for_xml("""<node><interface name="org.freedesktop.impl.portal.Settings">
  <method name="ReadAll"><arg type="as" direction="in"/><arg type="a{sa{sv}}" direction="out"/></method>
  <method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
  <signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
  <property name="version" type="u" access="read"/>
</interface></node>""").interfaces[0]
REDUCED = GLib.Variant("u", 1)


def answer(_connection, _sender, _path, _interface, method, parameters, invocation):
    if method == "ReadAll":
        settings = {"org.freedesktop.appearance": {"reduced-motion": REDUCED}}
        invocation.return_value(GLib.Variant("(a{sa{sv}})", (settings,)))
    elif parameters.unpack() == ("org.freedesktop.appearance", "reduced-motion"):
        invocation.return_value(GLib.Variant("(v)", (REDUCED,)))
    else:
        invocation.return_dbus_error("org.freedesktop.portal.Error.NotFound", "not set here")


def export(connection, _name):
    connection.register_object("/org/freedesktop/portal/desktop", INTERFACE, answer,
                               lambda *_: GLib.Variant("u", 2), None)


Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE, export, None, None)
GLib.MainLoop().run()
