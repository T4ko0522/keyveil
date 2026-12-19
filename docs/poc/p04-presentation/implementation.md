# P04　表示完了と起動順序の検証

`cargo test --manifest-path poc/Cargo.toml -p keyveil-poc-overlay` の `presentation_has_one_owner_and_requires_timestamp` で別要求、古い世代、時刻なし、重複承認を拒否することを確認した。本実装の state テストでは revoke 後の通知も拒否した。

Rune の OverlayHandle::after_presented を launcher の呼び出し元へ提供する。CLI は表示権を poll し、ハンドル取得から 500 ms 後に通知を要求する。この待ち時間ではアニメーションの終了を保証できない。ヘッドレス描画を実表示の承認には使わず、特権起動を無効に保つ。

`nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test presentation` で 2 件成功。表示権、模擬提示通知、非特権の Rust 子プロセスを組み合わせ、一度だけ起動できることを確認した。カウントダウン中の取消・切断・ロック・期限切れを模擬し、遅れて起動できないことも確認した。

2026-12-19、Niri 26.04 で Rust から Agent の模擬表示を起動し、500 ms 後に `after_presented` を要求した。5 秒の待ち時間内に、閉じておらず展開中の状態で `Presented(Some(_))` を受信した。コマンド実行は接続していない。
