{
  description = "Helm Linux desktop development shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
      formatters = with pkgs; [
        treefmt
        nixfmt
        rustfmt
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
    in
    {
      formatter.x86_64-linux = pkgs.writeShellApplication {
        name = "helm-format";
        runtimeInputs = formatters;
        text = ''exec treefmt "$@"'';
      };
      devShells.x86_64-linux.default = pkgs.mkShell {
        shellHook = ''
          if [ -x .githooks/pre-commit ] && ! git config --get core.hooksPath >/dev/null; then
            git config --local core.hooksPath .githooks
          fi
        '';
        packages =
          formatters
          ++ (with pkgs; [
            cargo
            skills
            rustc
            clippy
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

        RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        LIBCLANG_PATH = "${pkgs.lib.getLib pkgs.llvmPackages.libclang}/lib";
        # GPUI loads graphics and window system libraries at runtime.
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath desktop;
      };
    };
}
