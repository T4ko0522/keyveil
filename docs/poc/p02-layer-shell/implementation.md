# P02　Layer Shell の検証

2026-12-19、Niri 26.04 で開発用プレビューを起動。起動時に Wayland ライブラリを読み込めなかったため、開発シェルと配布ラッパーで探索先を共通化した。[Issue #1](https://github.com/T4ko0522/keyveil/issues/1)

`nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --overlay agent` で表示する。一時設定の `overlay.output` を横置き 2 出力と縦置き 1 出力へ順に切り替えて再起動し、Niri の layers と windows を比較した。各指定先で Overlay が現れ、既存ウィンドウの位置と寸法は変わらなかった。Layer Shell の configure は 644 × 328、上辺、余白 0、exclusive zone は -1。

隔離した Sway 1.12 の仮想 2 出力で Agent を表示。指定先を無効にして再度有効にするとレイヤーが戻らずプロセスだけ残る現象を 2 回再現した。[Issue #5](https://github.com/T4ko0522/keyveil/issues/5)

再配置時に表示を要求する修正後、指定先の無効化で残りの出力に移り、再接続で元の出力へ戻った。別出力の無効化と指定先の倍率変更（1、1.5、2 倍）ではレイヤーを再作成せず、論理サイズ 644 × 328 と背面のフォーカスを維持した。出力を指定しない場合も表示先の無効化で別の画面に復帰した。
