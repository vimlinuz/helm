{
  description = "Helm Linux desktop workspace and development shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay.url = "github:oxalica/rust-overlay";
  inputs.rust-overlay.inputs.nixpkgs.follows = "nixpkgs";

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      pkgs = import nixpkgs {
        system = "x86_64-linux";
        overlays = [ rust-overlay.overlays.default ];
      };
      rust = pkgs.rust-bin.stable.latest.minimal.override {
        extensions = [
          "rust-src"
          "rustfmt"
          "clippy"
        ];
      };
      formatters = with pkgs; [
        treefmt
        nixfmt
        rust
        taplo
        shfmt
      ];
      desktop = with pkgs; [
        wayland
        libxkbcommon
        libx11
        libxcb
        libxrandr
        libxi
        libxcursor
        vulkan-loader
        libglvnd
        fontconfig
        freetype
      ];
      fonts = pkgs.makeFontsConf {
        fontDirectories = [
          pkgs.inter
          pkgs.jetbrains-mono
        ];
      };
    in
    {
      packages.x86_64-linux.default = import ./packaging {
        inherit
          pkgs
          rust
          desktop
          fonts
          ;
      };
      formatter.x86_64-linux = pkgs.writeShellApplication {
        name = "helm-format";
        runtimeInputs = formatters;
        text = ''exec treefmt "$@"'';
      };
      devShells.x86_64-linux.default = pkgs.mkShell {
        shellHook = ''
          export HELM_SHELL="${pkgs.bashInteractive}/bin/bash"
          if [ -x .githooks/pre-commit ] && ! git config --get core.hooksPath >/dev/null; then
            git config --local core.hooksPath .githooks
          fi
        '';
        packages =
          formatters
          ++ (with pkgs; [
            skills
            rust-analyzer
            git
            pkg-config
            cmake
            ninja
            clang
            sqlite
            vulkan-tools
          ]);

        buildInputs =
          desktop
          ++ (with pkgs; [
            openssl
            zlib
            libgit2
            libsecret
          ]);

        FONTCONFIG_FILE = fonts;
        HELM_SPELL_DICT_DIR = "${pkgs.hunspellDicts.en_US}/share/hunspell";
        RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
        LIBCLANG_PATH = "${pkgs.lib.getLib pkgs.llvmPackages.libclang}/lib";
        # GPUI loads graphics and window system libraries at runtime.
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath desktop;
      };
    };
}
