{
  description = "Helm Linux desktop development shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { nixpkgs, ... }: {
    devShells.x86_64-linux.default =
      let
        pkgs = nixpkgs.legacyPackages.x86_64-linux;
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
      pkgs.mkShell {
        packages = with pkgs; [
          cargo
          rustc
          rustfmt
          clippy
          rust-analyzer
          git
          pkg-config
          cmake
          ninja
          clang
          sqlite
          vulkan-tools
        ];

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
