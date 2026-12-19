# P07　タッチイベントの模擬検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon --lib waiting_end_is_not_touch` を実行。待機終了と別要求の確認をタッチとしないことを確認した。物理キー・認証処理は利用していない。

`cargo test --manifest-path poc/Cargo.toml -p keyveil-daemon-poc` の 3 件も成功。試験用ファイルの inotify IN_OPEN と IN_CLOSE を Waiting/Ended として取得し、終了がタッチ確認にならないことを確認した。

次は実機ごとに pam-u2f、OpenPGP、SSH、WebAuthn、PIV の待機開始・終了・タッチの観測可能性を記録する。時刻の近さだけで対応付けない。[結論と制約](summary.md)

2026-12-19、通常の sudo の PAM 設定をリンク先まで確認し、pam_u2f.so が有効であることを確認した。既定の待機ファイルは root 所有の 0644 で、非特権の keyveild が起動を拒否した。[Issue #8](https://github.com/T4ko0522/keyveil/issues/8)

同日の実機検証では FIDO 2.1 対応の YubiKey に Rust から [authenticatorSelection](https://fidoalliance.org/specs/fido-v2.1-ps-20210615/fido-client-to-authenticator-protocol-v2.1-ps-20210615.html#authenticatorSelection) を送った。試験プログラムが同じチャネルの UPNEEDED で一時ファイルを開き、応答後に閉じた。実際の keyveild による通知子の起動、Niri のレイヤー表示、選択成功の応答、通知子の終了を確認した。資格情報の作成・署名・ PIN 入力は行っていない。
