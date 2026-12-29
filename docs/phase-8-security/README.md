# Phase 8　セキュリティ強化

[ユーザー起動の表示先 #114](https://github.com/T4ko0522/keyveil/issues/114) は [P22](../poc/p22-user-wayland/summary.md) を採用し、root による常時監視を廃止した。[自動設定](../../nix/compositor-profile.nix)を共通の接続処理から分け、接続前に表示先の指定を検証する。[通知の絞り込み](security.md#起動照合)と、固有 IPC を使わない [Niri ・ Sway ・ Labwc の回帰試験](../poc/p18-sudo-display/implementation.md#sddm-でのユーザー起動)が通過した。

従来の Sway 構成で [AI Sudo](../../poc/agent/tests/microvm.rs) と[通常の sudo、OpenPGP、SSH、Git HTTPS](../../poc/agent/tests/managed.rs) を再検証した。OpenPGP のキャッシュ確認中に[状態の読み取り](../../poc/agent/src/bin/microvm/status.rs)が 1 回失敗した。原因は未特定。条件を変えずに単独と Git HTTPS 直後の両方で成功した。

Git HTTPS はクローンと削除拒否の試験で各 1 回中断した。原因は未特定。[試験](../../poc/agent/src/bin/managed/git.rs)で入力画面の切り替わりを状態通知で判別し、削除拒否はサーバーの応答まで確認するようにした。変更後は単独と連続実行の両方で成功した。

[認可移行 #101](https://github.com/T4ko0522/keyveil/issues/101) は [PR #102](https://github.com/T4ko0522/keyveil/pull/102) で修正済み。 `79d3134` で表示権とローカル・ SSH の起動照合を再検証し、ダミー要求の試験 15 件が通過した。認証ヘルパーの受付と拒否は [Rust CI](https://github.com/T4ko0522/keyveil/actions/runs/52300802005/job/161747252479) で確認した。

[対話 SSH の端末サイズ変更 #104](https://github.com/T4ko0522/keyveil/issues/104) を修正。隔離 NixOS VM で、接続先の端末が手元の 24 行 80 列から 40 行 120 列への変更に追従することを確認した。

[PR #102](https://github.com/T4ko0522/keyveil/pull/102) で指摘された [Git HTTPS の参照名検証 #103](https://github.com/T4ko0522/keyveil/issues/103) を修正。隔離 NixOS VM で `main` と `feature@work` の両ブランチ、`機能` タグを一括送信し、送信先の参照名とコミット ID の一致を確認した。

[認可移行の第 6 段階](../adr/0004-broker-trust-boundary.md)まで隔離環境で検証を完了した。[AI Sudo の表示と起動許可](security.md#起動照合)を専用 UID に移し、[隔離 VM](../poc/p05-sudo-lifecycle/implementation.md#専用-uid-の表示と起動許可)で CLI ・ MCP の認証キャッシュ、保留・取消、表示先の不一致、ロックによる失効、[nh の構成切り替え](../poc/p05-sudo-lifecycle/implementation.md#nh-による構成の切り替え)を確認した。

Pinentry を専用 UID の管理下へ移した。[P19 の統合試験](../poc/p19-managed-agent/implementation.md#本体との統合)で署名・復号、キャッシュ、Git 署名、模擬タッチ待機、取消・切断・ロックによる失効を確認した。

[通常の sudo](../phase-6-desktop/desktop.md#sudo-の応答先)は隔離 VM で正規入力、キャッシュと失効、取消、ロックによる拒否を確認した。[SSH](../phase-5-credentials/credentials.md#ssh-の応答先) は専用 agent での接続・鍵登録・ Git 署名を確認した。認証前の取消、未登録の接続先、未確認のホスト鍵、ロック・切断時の鍵登録を拒否した。

[Git HTTPS](../phase-6-desktop/desktop.md#git-https-の認証先) で登録先との照合、取得・送信と上流での拒否を検証した。操作ごとに実行ディレクトリを分け、前の処理の終了直後に次の要求が失敗する問題を解消した。

[配布と回帰](../phase-7-compatibility/compatibility.md#検証範囲)では NixOS の導入・切り戻し、一般 Linux と AppImage での設定復元、認可サービス不在時の拒否を確認した。配布パッケージでの各操作と、現行の CLI ・ MCP での保留・取消・失効も再検証した。実カードのタッチは未検証。

[昇格と認証連携の照合 #101](https://github.com/T4ko0522/keyveil/issues/101) では実行対象の制限、Keyring の内部 UI の分離、[systemd のユーザー要求停止](../phase-6-desktop/desktop.md#systemd-password-agent)を確認した。削除済みのユーザー用設定を参照していたモジュール試験を修正し、システム要求への応答が明示的な設定に限られることを再確認した。実機での昇格と秘密入力は未検証。

[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) に対応し、本体と PoC の `zbus` を 6.9.0 に更新。3 つの `Cargo.lock` を `cargo audit` で検査し、脆弱性と警告はともに 0 件。隔離した D-Bus で認証の取り消し、セッションの失効、通知の表示と取り消し、デーモンの再起動要求を確認した。

Kani の[再検証用クレート](../../poc/agent/kani/Cargo.toml)で本体の状態遷移・結果の型・起動判定・検証定義を直接読み、GUI 依存を外した。ローカルで通常の回帰試験 3 件と Clippy に成功し、[GitHub Actions](https://github.com/T4ko0522/keyveil/actions/runs/51947513435) でも起動判定と状態遷移の有界検証が両方成功した。

age と PKCS#11 の [PIN 消去試験の競合 #72](https://github.com/T4ko0522/keyveil/issues/72) を 2 スレッドで再現。メモリの観測区間を排他し、同じ並行度で各 2 件を 100 回ずつ実行して全て成功した。

[秘密入力、起動照合、状態遷移](security.md)の検証を完了した。[隔離 VM](../poc/p10-secret-input/implementation.md#microvmnix-での連続要求)で認証ヘルパーの保護設定と要求間の分離を確認し、許可消費後の失効・切断を含む起動拒否を実ソケットで確認した。

[本実装のエラー処理と OS 操作](rust-safety.md)の削減目標を達成。ロック破損時の認証拒否と後始末を確認した。
