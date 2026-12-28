# Phase 8　セキュリティ強化

[認可移行の第 2 段階](../adr/0004-broker-trust-boundary.md)を進行中。[P18](../poc/p18-sudo-display/summary.md) の結果を基に、[AI Sudo の表示と起動許可](security.md#起動照合)を専用 UID に移した。[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#専用-uid-の表示と起動許可) で CLI ・ MCP の実 sudo と試験用 PAM、キャッシュ、保留と取消、表示先の不一致、起動前後のロック通知を確認した。nh は既存の世代間差分の読み取りと、模擬の差分・元コマンドを専用 UI へ渡す通信を確認した。次は隔離環境で nh の構成切り替えを検証する。

[昇格と認証連携の照合 #101](https://github.com/T4ko0522/keyveil/issues/101) では実行対象の制限、Keyring の内部 UI の分離、[systemd のユーザー要求停止](../phase-6-desktop/desktop.md#systemd-password-agent)を確認した。削除済みのユーザー用設定を参照していたモジュール試験を修正し、システム要求への応答が明示的な設定に限られることを再確認した。[AskPass ・ Pinentry の認証元照合](../phase-5-credentials/credentials.md#認証元との接続)は正規プロセスへの信頼が残る。実機での昇格と秘密入力は未検証。

[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) に対応し、本体と PoC の `zbus` を 6.9.0 に更新。3 つの `Cargo.lock` を `cargo audit` で検査し、脆弱性と警告はともに 0 件。隔離した D-Bus で認証の取り消し、セッションの失効、通知の表示と取り消し、デーモンの再起動要求を確認した。

Kani の[再検証用クレート](../../poc/agent/kani/Cargo.toml)で本体の状態遷移・結果の型・起動判定・検証定義を直接読み、GUI 依存を外した。ローカルで通常の回帰試験 3 件と Clippy に成功し、[GitHub Actions](https://github.com/T4ko0522/keyveil/actions/runs/51947513435) でも起動判定と状態遷移の有界検証が両方成功した。

age と PKCS#11 の [PIN 消去試験の競合 #72](https://github.com/T4ko0522/keyveil/issues/72) を 2 スレッドで再現。メモリの観測区間を排他し、同じ並行度で各 2 件を 100 回ずつ実行して全て成功した。

[秘密入力、起動照合、状態遷移](security.md)の検証を完了した。[隔離 VM](../poc/p10-secret-input/implementation.md#microvmnix-での連続要求)で認証ヘルパーの保護設定と要求間の分離を確認し、許可消費後の失効・切断を含む起動拒否を実ソケットで確認した。

[本実装のエラー処理と OS 操作](rust-safety.md)の削減目標を達成。ロック破損時の認証拒否と後始末を確認した。
