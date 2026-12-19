# P10　Rune 秘密入力の検証

1. ダミー値で SecretInput、take_secret、コピー、切り取り、Undo、貼り付け、IME、Debug と描画時の複製を確認する。
2. 送信、折りたたみ、切断、ロック、次の要求を模擬する。

## 環境と実測

2026-12-19、固定した Rune の SecretInput で貼り付け時の改行除去、マスク、Debug、コピー・切り取り・ Undo ・ IME の拒否を確認した。take_secret 後と折りたたみ・取消・切断・ロックを模した破棄後に再送できなかった。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p poc-credentials --lib` で再現できる。 [合格条件](summary.md)
