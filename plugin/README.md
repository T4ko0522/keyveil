# Keyveil のプラグイン

プラグインはツールごとに導入する。常駐プロセスはプラグインを探索しない。

- [age と agenix の YubiKey 認証](age/README.md)
- [PIV ・ PKCS#11 の PIN 入力とタッチ通知](pkcs11/README.md)
- [nh のローカルシステム切り替え](nh/README.md)

## 昇格用の Provider プラグイン

導入したツールが昇格を求めたときだけ起動する。拡張は `plugin/<ツール名>/` に Rust パッケージとして置く。昇格用の実行ファイルは [Plugin](../crates/cli/src/plugin.rs) と [ProviderAdapter](../crates/agent/src/preview.rs) を実装し、`keyveil_cli::plugin::run` に渡す。

1. ツール固有の入口が呼び出し元、対応する引数、適用先を検査し、実行する絶対パスと引数列を確定する。
2. Keyveil が要求 ID と作業場所を含む照合情報を作る。Provider はその要求のパッケージ差分だけを返す。実行コマンドや認証方針を差分から変更することはできない。
3. Keyveil が実コマンドと差分を表示する。表示・取消・起動は AI Sudo と同じ処理を使い、認証は sudo と PAM に委ねる。差分を共通 IPC や履歴に渡さない。

プラグインは実行元と同じユーザーの権限を持つ。信頼できる配布物だけを導入する。
