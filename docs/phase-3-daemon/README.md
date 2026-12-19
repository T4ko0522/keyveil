# Phase 3　常駐処理とタッチ通知

Unix ソケット、表示権管理、クライアント、systemd user service と Home Manager モジュールを実装した。[実装と制約](daemon.md)

実機で [ロック・解除時の通知終了と再送防止](../poc/p12-session-lock/implementation.md)、[YubiKey の選択要求とタッチ応答、通常 sudo の待機通知](../poc/p07-touch/implementation.md) を確認した。

隔離した D-Bus で[短時間のロックとスリープの失効](../poc/p12-session-lock/implementation.md)を確認。状態購読、設定検証と再読み込みを隔離した CLI とデーモンで確認した。通知の送信・取消と失敗後の再試行は模擬検証。実機での通知消去は未確認。

`nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin notifications -- target/debug/keyveild` で、一時 D-Bus の模擬通知サーバーと実 daemon を接続。待機 1 秒後の送信、終了時と reload による無効化時の同一 ID の取消、子プロセスの回収を確認した。実デスクトップへの送信は行っていない。

[配布用 unit の起動パス #25](https://github.com/T4ko0522/keyveil/issues/25) を修正。開発版 keyveild をビルド後、`nix develop -c cargo test --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --test unit -- --ignored` で配布処理の unit 部分を一時ディレクトリに適用し、絶対パスと systemd-analyze の検証が通った。ホストへの導入・起動は行っていない。

Home Manager の `services.keyveil.enable` と `installSkill` の全 4 組を、プロジェクトの既定パッケージと実モジュールで評価した。パッケージ・サービス・ Skill の有無と起動先が一致した。`nix develop -c cargo test --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --test home_manager -- --ignored` は設定を適用しない。
