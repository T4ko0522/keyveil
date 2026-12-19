# P10　Rune 秘密入力の検証

1. ダミー値で SecretInput、take_secret、コピー、切り取り、Undo、貼り付け、IME、Debug と描画時の複製を確認する。
2. 送信、折りたたみ、切断、ロック、次の要求を模擬する。

## 環境と実測

2026-12-19、固定した Rune の SecretInput で貼り付け時の改行除去、マスク、Debug、コピー・切り取り・ Undo ・ IME の拒否を確認した。take_secret 後と折りたたみ・取消・切断・ロックを模した破棄後に再送できなかった。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-credentials --lib` で再現できる。 [合格条件](summary.md)

## 仮想キーボードと表示権の失効

2026-12-20、[隔離 Sway](../p03-input-region/implementation.md#仮想-2-出力での切替)で、開発版 SSH AskPass に模擬の表示権を付与した。開発シェル内で次のコマンドを使う。

```sh
cargo build --offline -p keyveil-credentials --bin keyveil-ssh-askpass
cargo build --offline --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim nixpkgs#libxkbcommon -c poc/target/debug/wayland target/debug/keyveil-ssh-askpass --askpass
```

2 回ともダミー 5 文字を入力し、Caps Lock 警告の点灯・消灯と米国配列からドイツ配列への切替を確認。Sway の配列名と入力欄下の画素の変化を照合した。模擬の Revoked 後は Release が返り、標準出力は空でプロセスが失敗終了した。実 SSH 接続とホストのロックは行っていない。

同じ実行に `--askpass --focus` を指定し、模擬 daemon から表示中の AskPass に Focus を返した。Sway 1.12 では on-demand の再要求から 850 ms 間にキーボードの enter が届かず、入力欄をクリックした後に届いた。ダミー入力、配列切替、失効後の返却も確認した。ホストの入力先は変更していない。
