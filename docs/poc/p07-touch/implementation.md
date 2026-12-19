# P07　タッチイベントの模擬検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon --lib waiting_end_is_not_touch` を実行。待機終了と別要求の確認をタッチとしないことを確認した。物理キー・認証処理は利用していない。

`cargo test --manifest-path poc/Cargo.toml -p keyveil-daemon-poc` の 3 件も成功。試験用ファイルの inotify IN_OPEN と IN_CLOSE を Waiting/Ended として取得し、終了がタッチ確認にならないことを確認した。

次は実機ごとに pam-u2f、OpenPGP、SSH、WebAuthn、PIV の待機開始・終了・タッチの観測可能性を記録する。時刻の近さだけで対応付けない。[結論と制約](summary.md)

2026-12-19、実機で PC/SC、GnuPG と SSH のエージェントが稼働していた。確認した PAM 設定に pam-u2f はなく、yubikey-touch-detector の実行ファイルとユーザーサービスも見つからなかった。Keyveil が監視できる実認証の待機ファイルは特定できていない。
