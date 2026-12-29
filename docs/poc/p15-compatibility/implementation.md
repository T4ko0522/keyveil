# P15　複数コンポジター互換性の検証

## 隔離した Hyprland での再現手順

この試験での SSH AskPass の直接起動は認可移行前の手順。現行版は[専用の SSH サービス](../../phase-5-credentials/credentials.md#ssh-の応答先)を通す。

`nix develop` 内で次の対象をビルドする。PoC は短い一時パス、仮想画面で使える GPU レンダラー、Hyprland の Lua 設定と仮想入力プロトコルを必要とする。

```sh
cargo build --locked -p keyveil-overlay --features rune-ui --bin keyveil-preview --example presentation
cargo build --locked -p keyveil-cli --bin keyveil -p keyveil-daemon --bin keyveild -p keyveil-credentials --bin keyveil-ssh-askpass
cargo build --locked --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
TMPDIR=/dev/shm nix shell nixpkgs#hyprland nixpkgs#kdePackages.kwin nixpkgs#foot nixpkgs#grim nixpkgs#wl-clipboard -c poc/target/debug/wayland target/debug/keyveil-preview --hyprland
```

最後のコマンドの `target/debug/keyveil-preview --hyprland` を次の引数に替えて個別に確認する。

| 引数 | 検証内容 |
| --- | --- |
| `target/debug/examples/presentation --hyprland --timing` | 時刻付きの提示通知を 3 回取得 |
| `target/debug/keyveil-ssh-askpass --hyprland --focus` | 背面入力、明示フォーカス、折りたたみ、ホバー、再展開、模擬ロック |
| `--focus` を `--click`、`--sleep`、`--crash`、`--clipboard`、`--stationary` に変更 | 順にクリック入力、模擬スリープ、異常終了、コピー・切り取りと次要求への分離、同一座標での再クリック |

## 実測

KWin の仮想画面で Hyprland 0.57.2 を起動した。通常ウィンドウだけの状態で全画面時の非表示を有効にすると、プレビューのレイヤーが生成されなかった。未使用の特殊ワークスペースには数値 ID がなく、空の address が返った。[ワークスペース判定の修正 #39](https://github.com/T4ko0522/keyveil/issues/39) 後に 644 × 328 のレイヤーを確認した。

1280 × 720 の主出力で操作領域外のクリックが背面に届いた。最大化時は表示を維持し、通常・名前付き・特殊ワークスペースの切り替えに応じて全画面時だけ非表示になった。1600 × 900、1.25 倍の仮想出力へフォーカスを移しても表示先は変わらず、次の要求はその出力に設定した 1.25 倍の 805 × 410 で表示された。出力を削除すると主出力に移り、再接続で指定先に戻った。

開発版の presentation を起動してから時刻付きの提示通知を受け取るまでの 3 回の実測は 524.116 ms、207.684 ms、207.694 ms。AI Sudo や実コマンドの起動は行っていない。

専用 D-Bus の模擬 logind とダミー入力で SSH AskPass を検証した。[ホバー時のキー要求を修正 #41](https://github.com/T4ko0522/keyveil/issues/41) し、折りたたみと一時展開中にも背面が Shift を受け取った。再フォーカス、Caps Lock の点灯・消灯、英語からドイツ語への配列変更、模擬ロック・スリープでの空の応答、異常終了時の背面への入力復帰を確認した。クリップボードは毎回ポインターを外してから入力欄に移動し、[Sway と共通の 5 ケース](../p10-secret-input/implementation.md#専用クリップボードと要求間の分離)を確認した。

[再クリック #40](https://github.com/T4ko0522/keyveil/issues/40) の検証では、2 回目の AskPass が表示された後、クリック前後に Shift だけを送って背面への配送を確認する。修正前は再クリック時にポインターの進入、ボタン、キーボードの進入がいずれも 0 件だった。Wayland の通信をメモリ上で集計すると、両要求とも最初のバッファーでは入力領域が空で、クリック時点では座標を含んでいた。

Hyprland では秘密入力欄を最初のフレームから表示し、フォーカスのない入力欄を押したときだけ on-demand で再表示する。修正後の `--stationary` では、初回の入力領域にクリック位置が含まれ、クリック前だけ背面に Shift が届いた。2 回目も `keyveil focus` を使わずにダミー入力と応答を確認した。

[合格条件](summary.md)
