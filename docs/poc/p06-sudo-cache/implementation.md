# P06　認証キャッシュの検証

2026-12-19、Linux の Nix 開発環境で検証。sudo、PAM、実際の認証キャッシュ、秘密情報は使用していない。

`keyveil-agent` の契約テストでは、表示確認 100 ms に対し 3099 ms は起動不可、3100 ms は起動可能になる仮想時刻の境界を確認した。

## CLI と MCP の連続要求

[P05 の VM](../p05-sudo-lifecycle/implementation.md#microvmnix-での実行) で同じセッションから CLI、MCP、CLI、MCP の順に要求し、ゲストの sudo が PAM を呼び出した回数を記録した。キャッシュ無効時は 4 回、有効時は初回の 1 回だった。

## 非特権プロセスと実時間

```sh
CARGO_TARGET_DIR=/tmp/keyveil-agent-target nix develop --command cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test cache -- --nocapture
```

Rust fixture が受け取った `-k -A --` または `-A --` を検査し、模擬キャッシュ有無と組み合わせて観測イベントを返す。対象コマンドの `/mock/unused-target` は実行しない。`Invocation` の引数を `DirectChild` に渡し、`LaunchGate` に単調時刻の実経過を供給する。

| キャッシュ利用設定 | 模擬キャッシュ | 起動直前の経過 ms | プロセス終了まで ms | 模擬イベント |
| --- | --- | --- | --- | --- |
| false | なし | 0 | 0 | 認証要求 |
| false | あり | 0 | 0 | 認証要求 |
| true | なし | 3002 | 3003 | 認証要求 |
| true | あり | 3004 | 3005 | キャッシュ利用 |

4 条件を独立した Rust テストとして並列実行した。起動直前の経過時間を記録しており、子プロセス内部の開始時刻は直接計測していない。0 ms はミリ秒未満を切り捨てた値。

取消テストでは表示後 100 ms で取り消し、3051 ms に起動を試みても拒否された。3 秒経過前は起動可能にならないことも確認した。実時間の計 5 テストが成功し、全体のテスト実行は 3.05 秒。初回は fixture 未実装により 4 条件が失敗し、実装後に成功した。

実際の sudo キャッシュの共有範囲と失効条件は未検証。キャッシュ設定は CLI から上書きしない。

## 2026-12-19　Keyveil の実 sudo

Niri の一時設定で `agent_sudo.use_auth_cache = true` とし、`keyveil sudo --impact 説明 -- /run/current-system/sw/bin/id -u` を実行。タッチ要求があり、標準出力は 0、終了コードも 0。短時間で開始を観測できず、履歴は unknown になった。

同じ設定で表示権取得の 1.6 秒後に検証用 daemon を終了。CLI は disconnected を記録し、3 秒経過後にも対象 unit の起動記録はなかった。初回は空の許可ファイルが残ったが、修正後の再検証で削除を確認した。

### 連続する要求の再認証

同じ一時設定で [P05 の timeout](../p05-sudo-lifecycle/implementation.md) の終了直後に Rust から別の `keyveil sudo` で `/run/current-system/sw/bin/sleep 2` を起動した。両方の履歴でキャッシュ利用が有効。両方で FIDO のタッチ案内が標準出力に出た。2 件目は成功し、CLI と履歴の終了コードは 0。

非特権の一時サービスを同じ起動条件で 2 回作ると、制御端末はなく、親 PID は同じでセッション ID が異なった。[sudo 1.9.17p2 の判定](https://github.com/sudo-project/sudo/blob/v1.9.17p2/plugins/sudoers/timestamp.c#L887-L892)は global 以外でセッションが異なる記録を無効とする。実際の認証記録は読み取っておらず、再認証の原因は未確定。

### 専用端末の再利用

[Issue #15](https://github.com/T4ko0522/keyveil/issues/15) に対し、専用端末を保持する user service を導入。実装と同じ端末取得処理を使った非特権の Rust 検証で、同じサービスから順に起動した 2 プロセスの親 PID、セッション ID、制御端末番号の一致を確認した。

[P05 の実 sudo](../p05-sudo-lifecycle/implementation.md#専用端末での認証案内) では初回の認証が成立せず、2 件目は起動していない。

2026-12-20 にキャッシュ利用を有効にし、同一の Rust プロセスから別々の `keyveil sudo` で `/run/current-system/sw/bin/sleep 2` を連続実行した。初回だけ YubiKey にタッチした。inotify で pam-u2f 待機ファイルの open を検出したのは初回だけ。sudo の記録で同じ制御端末を使った 2 回の root セッションの開始・終了を確認。履歴はいずれも success、終了コード 0、経過時間は順に 20.897 秒と 7.178 秒だった。

### 呼び出し元の分離

`nix develop -c cargo test --offline -p keyveil-cli --bin keyveil session::isolation` で、非特権の 2 プロセスに setsid と専用 PTY を使わせ、端末番号の違いを確認した。Unix ソケットのピア PID からセッション ID を取得し、一方の再利用キーを他方のピアまたは別の daemon ID で使うと拒否された。未使用時間は 299999 ms で受付可、300000 ms で不可。これは Keyveil の判定で、sudo の認証記録の有効期限は測っていない。

## 起動前の再確認が遅延した場合

[P05 の隔離 VM](../p05-sudo-lifecycle/implementation.md#起動前の再確認の遅延) で各設定につき 5 件の要求を送った。試験用 PAM の認証はキャッシュ無効時に 5 回、有効時は初回の 1 回だけだった。有効時は保留後の再開を含めて同じ昇格セッションを再利用した。実機の sudo キャッシュの端末間共有と失効時刻は未検証。

## 端末別の認証と失効

隔離 VM で sudo に `timestamp_type=tty`、`timestamp_timeout=0.1`（6 秒）を指定した。別セッションの制御端末 A、B からゲストの `/run/wrappers/bin/sudo` を直接呼び、試験用 PAM の認証回数を記録した。端末を操作した Rust 試験は一時的なもので、リポジトリには含まれない。

A、B、A、B、8 秒待機後の A の順に実行すると、累積認証回数は 1、2、2、2、3 回だった。終了コードは全て 0。Keyveil 独自のセッション再利用や実機の設定はこの試験の対象外。
