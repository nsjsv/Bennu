{
  description = "Bennu, a multi-column file manager for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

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
