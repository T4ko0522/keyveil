# P02　Layer Shell の検証

2026-12-19、Niri 26.04 で開発用プレビューを起動。起動時に Wayland ライブラリを読み込めなかったため、開発シェルと配布ラッパーで探索先を共通化した。[Issue #1](https://github.com/T4ko0522/keyveil/issues/1)

`nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --overlay agent` で表示する。一時設定の `overlay.output` を横置き 2 出力と縦置き 1 出力へ順に切り替えて再起動し、Niri の layers と windows を比較した。各指定先で Overlay が現れ、既存ウィンドウの位置と寸法は変わらなかった。Layer Shell の configure は 644 × 328、上辺、余白 0、exclusive zone は -1。

隔離したコンポジターで表示中の倍率変更と仮想出力の着脱を検証する。
