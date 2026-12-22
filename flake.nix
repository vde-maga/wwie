{
  description = "wwie — calcula a que horas termina um filme, com deteção de créditos";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;

      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];

      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;

      wwie =
        pkgs:
        pkgs.rustPlatform.buildRustPackage {
          pname = "wwie";
          inherit version;
          src = self;
          cargoLock.lockFile = ./Cargo.lock;

          # Os testes são puros (não abrem ficheiros de media).
          doCheck = true;

          meta = {
            description = "A que horas termina o filme? Duração e créditos, só com Rust";
            homepage = "https://github.com/vde-maga/wwie";
            license = lib.licenses.mit;
            mainProgram = "wwie";
            platforms = lib.platforms.unix;
          };
        };
    in
    {
      packages = forAllSystems (pkgs: {
        default = wwie pkgs;
        wwie = wwie pkgs;
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = lib.getExe (wwie pkgs);
        };
        wwie = {
          type = "app";
          program = lib.getExe (wwie pkgs);
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt-rfc-style);

      checks = forAllSystems (pkgs: {
        default = wwie pkgs;
      });
    };
}
