# 在真的 NixOS 上按 README 的配置装上 Bennu，看用得起来：窗口出得来（运行时才加载的库找得到）、
# 搜索服务作为用户服务起得来、D-Bus 认得唤起服务、受限启动器跑得起 /nix/store 里的程序。
# 跑法（要 KVM）：nix build -L .#checks.x86_64-linux.nixos
{ pkgs, bennu }:

pkgs.testers.runNixOSTest {
  name = "bennu-nixos";

  nodes.machine =
    { pkgs, ... }:
    {
      users.users.alice = {
        isNormalUser = true;
        uid = 1000;
        linger = true;
      };
      environment.systemPackages = [
        bennu
        pkgs.sway
      ];
      systemd.packages = [ bennu ];
      services.dbus.packages = [ bennu ];
      virtualisation.memorySize = 2048;
    };

  testScript = ''
    def alice(command):
        # su 不开登录会话：用户服务管理器和会话总线要自己指过去（alice 设了 linger，它们一直在）。
        return (
            "su - alice -c 'export XDG_RUNTIME_DIR=/run/user/1000 "
            f"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus; {command}'"
        )

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("user@1000.service")

    with subtest("bennu runs"):
        machine.succeed(alice("bennu --version"))

    with subtest("the search service starts as a user service"):
        machine.succeed(alice("systemctl --user start bennu-search.service"))
        machine.wait_until_succeeds(alice("systemctl --user is-active bennu-search.service"), timeout=60)

    with subtest("D-Bus can activate Bennu"):
        activatable = machine.succeed(alice("busctl --user list --activatable --no-legend"))
        assert "io.github.nsjsv.Bennu" in activatable, activatable

    with subtest("the confinement launcher runs programs from /nix/store"):
        hostname = machine.succeed(
            alice(
                "${bennu}/lib/bennu/bennu-confine --read /etc/hostname -- "
                "/run/current-system/sw/bin/cat /etc/hostname"
            )
        )
        assert hostname.strip() == "machine", hostname

    with subtest("the window opens"):
        machine.succeed(
            alice(
                "WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 "
                "setsid sway > /tmp/sway.log 2>&1 < /dev/null &"
            )
        )
        machine.wait_until_succeeds("ls /run/user/1000/wayland-1", timeout=60)
        machine.succeed(
            alice("WAYLAND_DISPLAY=wayland-1 setsid bennu > /tmp/bennu.log 2>&1 < /dev/null &")
        )
        tree = "SWAYSOCK=$(ls /run/user/1000/sway-ipc.*.sock) swaymsg -t get_tree"
        # 标题以 Bennu 开头的窗口（匹配 `"name": "Bennu`，模式里不放引号和空格，免得几层转义）。
        window = f"{tree} | grep -q name.:..Bennu"
        machine.wait_until_succeeds(alice(window), timeout=120)
        # 开出来以后还在：没有因为缺库、画不出来而退出。
        machine.sleep(5)
        machine.succeed(alice(window))
        print(machine.succeed("cat /tmp/bennu.log"))
  '';
}
