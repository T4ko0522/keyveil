# Phase 8　セキュリティ強化

Kani の[再検証用クレート](../../poc/agent/kani/Cargo.toml)を追加。本体の状態遷移・結果の型・起動判定・検証定義を直接読み、GUI 依存を外した。Kani 0.69.0 の 2 件と通常の回帰試験 3 件、Clippy が成功。手動 CI も同じ対象に変更し、GitHub 上での実行は未確認。

age と PKCS#11 の [PIN 消去試験の競合 #72](https://github.com/T4ko0522/keyveil/issues/72) を 2 スレッドで再現。メモリの観測区間を排他し、同じ並行度で各 2 件を 100 回ずつ実行して全て成功した。

[秘密入力、起動照合、状態遷移](security.md)の検証を完了した。[隔離 VM](../poc/p10-secret-input/implementation.md#microvmnix-での連続要求)で認証ヘルパーの保護設定と要求間の分離を確認し、許可消費後の失効・切断を含む起動拒否を実ソケットで確認した。

[本実装のエラー処理と OS 操作](rust-safety.md)の削減目標を達成。ロック破損時の認証拒否と後始末を確認した。
