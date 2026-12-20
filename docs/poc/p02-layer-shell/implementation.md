# P02　Layer Shell の検証

2026-12-19、Niri 26.04 で開発用プレビューを起動。起動時に Wayland ライブラリを読み込めなかったため、開発シェルと配布ラッパーで探索先を共通化した。[Issue #1](https://github.com/T4ko0522/keyveil/issues/1)

`nix develop -c cargo run -p keyveil-overlay --features rune-ui --bin keyveil-preview -- --overlay agent` で表示する。一時設定の `overlay.output` を横置き 2 出力と縦置き 1 出力へ順に切り替えて再起動し、Niri の layers と windows を比較した。各指定先で Overlay が現れ、既存ウィンドウの位置と寸法は変わらなかった。Layer Shell の configure は 644 × 328、上辺、余白 0、exclusive zone は -1。

隔離した Sway 1.12 の仮想 2 出力で Agent を表示。指定先を無効にして再度有効にするとレイヤーが戻らずプロセスだけ残る現象を 2 回再現した。[Issue #5](https://github.com/T4ko0522/keyveil/issues/5)

再配置時に表示を要求する修正後、指定先の無効化で残りの出力に移り、再接続で元の出力へ戻った。別出力の無効化と指定先の倍率変更（1、1.5、2 倍）ではレイヤーを再作成せず、論理サイズ 644 × 328 と背面のフォーカスを維持した。出力を指定しない場合も表示先の無効化で別の画面に復帰した。

## 全画面の切替

Xvfb、Niri 26.04、foot を PATH に置き、開発シェルで `poc/target/debug/wayland target/debug/keyveil-preview --niri` を実行する。Nix では Niri 用の X11、Xcursor、Xi、Xrandr、xkbcommon、GL のライブラリ探索先を `KEYVEIL_NIRI_LIBS` に指定した。専用ソケットと一時設定で作業出力への追従と全画面時の非表示を有効にした。

修正前は再作成したレイヤーで提示前のキー解放が適用されず、全画面解除で foot のフォーカスが外れた。次の更新でも解放するよう修正し、全画面化と解除を 2 往復。レイヤー数は 1→0→1→0→1 で、各切替後の foot のフォーカスを維持し、パネルへのキーボードの enter は 0 件だった。

## 映像ケーブルの抜き差し

2026-12-20、Niri の実機 3 出力で、一時設定の `overlay.output` を DP-1（VG258）に固定した。開発版の `keyveild` と `keyveil notify` を専用の実行時ディレクトリで起動し、標準入力を開いたまま DP-1 の映像ケーブルを抜き、同じ端子に挿し直した。

`niri msg -j layers` で Keyveil の表示先を追うと、切断時に一度レイヤーが消え、HDMI-A-1 に移った。再接続後は通知プロセスを再起動せず DP-1 に戻った。試験後に 3 出力すべてが有効であることを確認した。
