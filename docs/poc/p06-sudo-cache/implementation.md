# P06　認証キャッシュの検証

2026-12-19、Linux の Nix 開発環境で検証。sudo、PAM、実際の認証キャッシュ、秘密情報は使用していない。

`keyveil-agent` の契約テストでは、表示確認 100 ms に対し 3099 ms は起動不可、3100 ms は起動可能になる仮想時刻の境界を確認した。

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
