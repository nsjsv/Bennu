{
  description = "Bennu, a multi-column file manager for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  # CI 把 main 上每个提交编好的成品放在这里：`nix run`、`nix build` 会问要不要用它，用了就
  # 直接下载，不在本机编。系统配置里用的话要在 nix.settings 里加同样两项（见 README）。
  nixConfig = {
    extra-substituters = [ "https://bennu.cachix.org" ];
    extra-trusted-public-keys = [ "bennu.cachix.org-1:E+Sn0e5rPRSzreRVPQ+kCKXRFxL/0mxu3BiD6+FXXAg=" ];
  };

  outputs =
    { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in
    {
      packages.${system} = {
        bennu = pkgs.callPackage ./packaging/nix/package.nix { };
        default = self.packages.${system}.bennu;
      };

      # 在 NixOS 虚拟机里装上实际用一遍，要 KVM：nix build -L .#checks.x86_64-linux.nixos
      checks.${system}.nixos = import ./packaging/nix/nixos-test.nix {
        inherit pkgs;
        bennu = self.packages.${system}.bennu;
      };
    };
}
