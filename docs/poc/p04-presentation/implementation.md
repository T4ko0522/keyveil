# P04　表示完了と起動順序の検証

`cargo test --manifest-path poc/Cargo.toml -p keyveil-poc-overlay` の `presentation_has_one_owner_and_requires_timestamp` で別要求、古い世代、時刻なし、重複承認を拒否することを確認した。本実装の state テストでは revoke 後の通知も拒否した。

CLI は表示権の取得後、ハンドル取得から 500 ms 以降に Rune の `after_presented` を要求する。時刻付き通知の受信時にパネルの表示アニメーションが終わり、コマンドが展開状態にあることを確認する。実機の起動結果は [P05](../p05-sudo-lifecycle/implementation.md) を参照。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test presentation` で 2 件成功。表示権、模擬提示通知、非特権の Rust 子プロセスを組み合わせ、一度だけ起動できることを確認した。カウントダウン中の取消・切断・ロック・期限切れを模擬し、遅れて起動できないことも確認した。

2026-12-19、Niri 26.04 で Rust から Agent の模擬表示を起動し、500 ms 後に `after_presented` を要求した。5 秒の待ち時間内に、閉じておらず展開中の状態で `Presented(Some(_))` を受信した。コマンド実行は接続していない。

実 CLI の `Execution::poll` を直接呼ぶテストを 3 件追加。通知が無いまま 120 秒経過しても起動しないこと、起動可能時刻と同時に保留すると新しい通知まで起動しないことを、キャッシュ設定の両方で確認した。初回通知が 60 秒遅れても受信時から 3 秒待ち、重複通知で期限を変えないことも確認。`nix develop -c cargo test --offline --locked -p keyveil-cli --bin keyveil execution::` の 8 件、PoC の presentation の 2 件と CLI の対象 Clippy が成功した。時刻はテストで与え、実 sudo と実コンポジターの競合は検証していない。

## 隔離した Sway での起動許可

2026-12-25、[試験ディレクトリ名の不一致 #48](https://github.com/T4ko0522/keyveil/issues/48) を修正。`kv-w-<PID>` と実行時ディレクトリの一致、権限、直下のソケットを検査する。回帰テストが通り、描画の変更後も隔離 Sway で提示時刻を 72 区間取得できた。

Sway 1.12 の仮想出力で以下を 3 回実行した。専用の Wayland ソケットを使い、起動するのは検証用バイナリ自身の `--marker` だけ。実 sudo、daemon、認証キャッシュは使わない。

```sh
nix develop -c cargo build --offline --locked -p keyveil-cli --example presentation_probe
nix develop -c cargo build --offline --locked --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
nix shell nixpkgs#sway-unwrapped -c nix develop -c poc/target/debug/wayland target/debug/examples/presentation_probe --timing
```

Rune に時刻付き提示通知を要求した更新内で折りたたみ・再展開を切り替え、古い世代の通知と起動許可が使えないことを確認した。再展開後の有効な通知で LaunchGate が起動可能になった直後、文字選択と解除を入れると元の許可は失効した。再度の提示後に新しい許可で子プロセスが 1 回だけ起動した。イベントは検証コードから送信し、実 CLI の通知受信ループと表示権の再照合は通していない。
