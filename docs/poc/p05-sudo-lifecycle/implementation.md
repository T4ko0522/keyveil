# P05　実行と取消の検証

2026-12-19、Linux 上で Rust fixture のみを使用。管理者権限、sudo、実認証は使用していない。

```sh
CARGO_TARGET_DIR=/tmp/keyveil-agent-target nix develop --command cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test process
```

初回 5 テストが成功。空引数、改行、引用符、環境変数風の文字列をシェル展開せず渡し、`/tmp` での実行、終了コード 7、独立した stderr を確認した。待機中の子を kill 後 wait し、子孫が予定したファイル作成も発生しなかった。

子孫停止用 API の未実装によるコンパイル失敗を確認した後、プロセスグループを追加して成功した。初期の引数検証テストは環境の rustup 未設定により実行できず、Nix 開発環境で再実行した。

次は隔離した実機で sudo/PAM の拒否・キャッシュ・開始通知・取消を確認する。終了コードのみで認証成否を決めない。子孫のグループ離脱や zombie の残存は別途検証する。

当初は実行開始の観測がない場合、終了コード 0 でも結果不明とした。

[短いコマンドの判定変更](../../phase-4-agent-sudo/agent-sudo.md#状態の検証)後に上記の 11 件を再実行し、すべて通過。開始を観測しなくても終了コード 0 は成功、7 は失敗で、認証の状態は不明のままだった。終了確定後の取消では結果を変えず、取消要求後に停止を確認できない場合は結果不明を維持した。

## 2026-12-19　Keyveil の実 sudo

Niri と YubiKey を使い、一時ディレクトリで同じビルドの `keyveild` と `keyveil sudo --impact 説明 -- /run/current-system/sw/bin/sleep 2` を起動。既定のキャッシュ無効設定で Rune の表示後にタッチした。

- 初回は Rune がプロセスを終了し、受付だけが残った。`orderly_exit` 適用後、実行開始を観測し、終了コード 0 と履歴の success を確認。
- `sleep 20` は sudo のセッション開始後に × で取り消した。CLI は 130、履歴は cancelled。対象 unit は inactive になり、要求の許可ファイルも消えた。
- `timeout 2 /run/current-system/sw/bin/sleep 5` は認証が成立せず、開始を観測しなかった。CLI は 1、履歴は unknown。再検証では一時設定でキャッシュ利用を有効にし、YubiKey 認証後に sudo セッションの開始と約 2 秒後の終了を確認。CLI は 124、履歴は failed、終了コード 124。

次は認証拒否とコマンド失敗を区別できる観測方法、別の cgroup に移る子孫の扱いを検証する。

### 専用端末での認証案内

[Issue #14](https://github.com/T4ko0522/keyveil/issues/14) の原因は、[sudo の PAM 会話処理](https://github.com/sudo-project/sudo/blob/v1.9.17p2/plugins/sudoers/auth/pam.c#L753)が優先する制御端末がなく、[情報メッセージの出力先](https://github.com/sudo-project/sudo/blob/v1.9.17p2/src/conversation.c#L83)が標準出力になっていたこと。

修正後の Keyveil でキャッシュ利用を有効にし、Rust から `sleep 2` を要求。sudo の制御端末と pam-u2f 待機ファイルの open を観測した。標準出力は 0 バイト、標準エラーは 92 バイト。認証は成立せず、終了コードは 1、履歴は unknown。

2026-12-20 に [P06 の連続実行](../p06-sudo-cache/implementation.md#専用端末の再利用)で再検証。認証成功時も再利用時も標準出力は 0 バイトで、タッチ案内は混入しなかった。標準エラーは各 161 バイト。長さだけを取得したため内容は未確認。

### 標準エラーの再調査

2026-12-20 に Rust から `keyveil sudo` で `sleep 2` を連続実行し、標準出力と標準エラーを別々に取得した。現行ビルドで 2 回、通知終了時の変更（`d622685`）を除いて再ビルドし、前回と同じタッチ待機監視を使って 2 回実行。いずれも終了コード 0、履歴は success、両出力は 0 バイトだった。

前回の標準エラー本文は保存されておらず、journal からも復元できなかった。pam_env の警告は標準エラーが空の実行でも記録された。出力元は未特定。再発時は標準エラーの内容をその場で確認し、機密情報を除いた要点だけを記録する。

## パスワード未入力と重複要求

Niri 実機で専用の daemon と履歴を使い、ユーザーの systemd ソケットに接続して `keyveil sudo` から `/run/current-system/sw/bin/true` を要求した。試験時の sudo の PAM 設定に pam-u2f はなく、パスワード未入力で終了した。画面は「Result unknown」「Exit code 1」。結果表示中の別要求は起動前に rejected となった。認証拒否を確定できる記録は確認できなかった。

120 秒の表示期限後も履歴は unknown、理由は unverified、終了コードは 1。daemon は idle に戻り、パネル、許可ファイル、専用サービスは残らなかった。

## 起動前の再確認の遅延

[Issue #83](https://github.com/T4ko0522/keyveil/issues/83) の修正後、2026-12-26 に `poc/agent/vm/default.nix` の `testSudoOnly` で実 sudo を検証した。CLI とデーモンの一時コピーに Rust の計測処理を加え、昇格セッションの準備完了後、表示権の定期確認と起動直前の再確認への応答を各 650 ms 遅らせた。対照は各 200 ms。画面操作と認証はゲスト内で行い、試験用 PAM で認証回数を記録した。

キャッシュの有無それぞれで、650 ms の成功 2 回、終了コード 7、折りたたみによる保留と再展開、200 ms の成功を確認した。計 10 件で対象の開始と終了、CLI と履歴の結果が一致した。保留中は対象が起動せず、[認証回数](../p06-sudo-cache/implementation.md#起動前の再確認が遅延した場合)も増えなかった。各 650 ms の場合、起動または保留が確定するまでに 1,299〜1,301 ms かかった。
