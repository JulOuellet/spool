{
  description = "spool";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = {
    self,
    nixpkgs,
  }: let
    system = "x86_64-linux";
    pkgs = nixpkgs.legacyPackages.${system};
  in {
    devShells.${system}.default = pkgs.mkShell {
      packages = with pkgs; [
        cargo
        rustc
        rust-analyzer
        clippy
        rustfmt
        pkg-config
        sqlite
        nodejs
        wrapGAppsHook4
        cargo-tauri
        electron
      ];

      buildInputs = with pkgs; [
        webkitgtk_4_1
        librsvg
      ];

      # Lets the Tauri window find GTK settings schemas (display scale on Wayland).
      shellHook = ''
        export XDG_DATA_DIRS="$GSETTINGS_SCHEMAS_PATH:$XDG_DATA_DIRS"
      '';

      RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
    };
  };
}
