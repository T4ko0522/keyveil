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

## 実 sudo と文字選択

隔離 VM の Sway と実 UI に仮想ポインターで文字選択を送り、primary selection が空でないことを確認した。認証キャッシュ有効の要求を 4 秒間選択したまま保ち、対象が起動せず、試験用 PAM の認証回数が増えず、履歴に終了がないことを確認した。クリックで選択を解除すると、実 sudo が対象を完了し、CLI の終了コード 0 と履歴の成功が一致した。要求の受付と終了は各 1 件で、開始・終了の観測ファイルは重複作成を拒否する。PAM はゲスト専用の試験用処理を使用した。

```sh
nix develop -c cargo test --locked -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test microvm sudo_requests_in_disposable_guest -- --ignored --nocapture
```

専用の選択検証を含む VM 試験 1 件が成功した。物理入力と実キーは対象外。

昇格セッション準備完了後の最終表示権確認と文字選択の競合も、一時的な検証用 CLI を使って同じ隔離 VM で確認した。準備完了直後に CLI を同期し、仮想ポインターで実 UI の文字を選択して primary selection を確認した後、最終確認を再開した。セッションの保留応答を受けた状態で 4 秒間、試験用 PAM と対象が起動せず、終了履歴もないことを確認した。選択解除後は対象が終了し、CLI の終了コード 0 と履歴の成功が一致した。

キャッシュ無効・有効を各 1 回試し、どちらも解除後の PAM 認証は 1 回だった。有効の場合も初回認証であり、認証再利用はこの試験の対象外。同期点と保留の観測を追加した一時コピーによる検証で、永続の回帰試験には含まない。
