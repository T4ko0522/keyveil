{ python3Packages }:
let
  inherit (python3Packages) buildPythonApplication buildPythonPackage fetchPypi;
  wheel =
    pname: version: sha256:
    fetchPypi {
      inherit pname version sha256;
      format = "wheel";
      dist = "py3";
      python = "py3";
    };
  # Flowmark 0.8.0 passes an empty backup suffix for --nobackup, rejected by strif 3.2.
  strif = buildPythonPackage rec {
    pname = "strif";
    version = "3.0.1";
    format = "wheel";
    src = wheel pname version "5dca44af3ff2f8a947a0398b619d138014f4d29a5aaf6c7e73fe7bec5f5973da";
  };
in
buildPythonApplication rec {
  pname = "flowmark";
  version = "0.8.0";
  format = "wheel";
  src = wheel pname version "628c9f52b63cdfb78112196ae68c36f6107cc2ee0afdd55d631242a7eb9d15da";
  # treefmt counts timestamp changes as edits, even when the bytes match.
  postInstall = ''
    substituteInPlace "$out/${python3Packages.python.sitePackages}/flowmark/reformat_api.py" \
      --replace-fail 'if check:' 'if check or (inplace and not would_change):'
  '';
  dependencies = with python3Packages; [
    marko
    pathspec
    regex
    strif
    typing-extensions
  ];
}
