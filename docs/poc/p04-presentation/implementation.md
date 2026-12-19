# P04　表示完了と起動順序の検証

`cargo test --manifest-path poc/Cargo.toml -p keyveil-poc-overlay` の `presentation_has_one_owner_and_requires_timestamp` で別要求、古い世代、時刻なし、重複承認を拒否することを確認した。本実装の state テストでは revoke 後の通知も拒否した。

CLI は表示権の取得後、ハンドル取得から 500 ms 以降に Rune の `after_presented` を要求する。時刻付き通知の受信時にパネルの表示アニメーションが終わり、コマンドが展開状態にあることを確認する。実機の起動結果は [P05](../p05-sudo-lifecycle/implementation.md) を参照。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test presentation` で 2 件成功。表示権、模擬提示通知、非特権の Rust 子プロセスを組み合わせ、一度だけ起動できることを確認した。カウントダウン中の取消・切断・ロック・期限切れを模擬し、遅れて起動できないことも確認した。

2026-12-19、Niri 26.04 で Rust から Agent の模擬表示を起動し、500 ms 後に `after_presented` を要求した。5 秒の待ち時間内に、閉じておらず展開中の状態で `Presented(Some(_))` を受信した。コマンド実行は接続していない。
