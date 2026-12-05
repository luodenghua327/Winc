{ pkgs ? import <nixpkgs> {} }:
# comment
let
  name = "world ${pkgs.lib.version}";
  esc = "\x41 \${name}";
  num = 1.5e-3 + .5 + 42;
  foo-in = my-import or-else;
  merged = pkgs/* c */ // import ./in/x;
  script = ''
    echo ''${var} ${name}
  '';
  services.nginx."a b".enable = name == "x";
in pkgs.mkShell { buildInputs = [ ./path/to ]; }
