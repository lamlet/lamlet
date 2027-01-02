{
  description = "Lamlet flake environment";
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay.url = "github:oxalica/rust-overlay";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = {
    nixpkgs,
    rust-overlay,
    flake-utils,
    ...
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        overlays = [(import rust-overlay)];
        pkgs = import nixpkgs {
          inherit system overlays;
        };
        init_lua_clean = pkgs.writeText "init_clean.lua" ''
          vim.filetype.add({ extension = { lam = "lamlet" } })
          vim.diagnostic.config({ virtual_text = true })
          vim.lsp.config("lamlet", {
            cmd = { "lamlet-lsp" },
            filetypes = { "lamlet" },
          })
          vim.lsp.enable("lamlet")
        '';
      in {
        devShells.default = with pkgs;
          mkShell {
            shellHook = ''
              export PATH="$PWD/target/debug:$PATH"
              export LSP_LUAINIT=${init_lua_clean}
            '';
            buildInputs = [
              (pkgs.rust-bin.fromRustupToolchainFile
                ./rust-toolchain.toml)
            ];
          };
      }
    );
}
