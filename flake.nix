{
  description = "BLE to MQTT bridge for the Prêt à Pousser Modulo indoor garden";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs:
        let
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: type:
              let name = baseNameOf path; in
              !(builtins.elem name [ "target" "result" "result-bin" ".direnv" ]);
          };
          modulo-bridge = pkgs.rustPlatform.buildRustPackage {
            pname = "modulo-bridge";
            version = "0.1.0";
            inherit src;
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.dbus ];
            meta = with pkgs.lib; {
              description = "BLE to MQTT bridge for the Prêt à Pousser Modulo";
              mainProgram = "modulo-bridge";
              license = licenses.mit;
            };
          };
          container = pkgs.dockerTools.buildLayeredImage {
            name = "modulo-bridge";
            tag = "0.1.0";
            contents = [ modulo-bridge ];
            config = {
              Entrypoint = [ "/bin/modulo-bridge" ];
              Env = [
                "DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket"
                "RUST_LOG=info"
              ];
            };
          };
        in
        {
          inherit modulo-bridge container;
          default = modulo-bridge;
        });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            pkg-config
            dbus
          ];
        };
      });

      checks = forAllSystems (pkgs: {
        default = self.packages.${pkgs.system}.modulo-bridge;
      });
    };
}
