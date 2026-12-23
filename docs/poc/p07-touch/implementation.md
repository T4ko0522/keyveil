# P07　タッチイベントの検証

2026-12-19、Nix 開発環境で `cargo test -p keyveil-daemon --lib waiting_end_is_not_touch` を実行。待機終了と別要求の確認をタッチとしないことを確認した。物理キー・認証処理は利用していない。

`cargo test --manifest-path poc/Cargo.toml -p keyveil-daemon-poc` の 3 件も成功。試験用ファイルの inotify IN_OPEN と IN_CLOSE を Waiting/Ended として取得し、終了がタッチ確認にならないことを確認した。

## OpenPGP の待機通知

`nix develop -c cargo run --locked --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin notifications -- target/debug/keyveild` で専用バスの実デーモンに模擬検出器を接続した。GPG 待機で通知子を起動し、終了・切断・設定無効化で標準入力が閉じた。U2F の開始だけでは起動せず、同時に開いた待機ファイルの通知は GPG 待機の終了後も続いた。通知子は Rust の試験用プロセスに置き換えた。

## 通常の sudo

2026-12-19、通常の sudo の PAM 設定をリンク先まで確認し、pam_u2f.so が有効であることを確認した。既定の待機ファイルは root 所有の 0644 で、非特権の keyveild が起動を拒否した。[Issue #8](https://github.com/T4ko0522/keyveil/issues/8)

修正後、非特権の開発版 keyveild の一時設定で `[touch] waiting_file` に `/run/user/<UID>/pam-u2f-authpending` を指定した。利用者が `sudo -k -- /run/current-system/sw/bin/true && echo OK` を実行し、通知を目視してから YubiKey にタッチし、端末で OK を確認した。

待機ファイルの IN_OPEN を Rust で観測してから 25 ms 後に通知子、102 ms 後に Niri のレイヤーを確認した。同じ起点から 3,250 ms 後には IN_CLOSE を検出し、両方が消えていた。観測中のフォーカス移動はなかった。

## FIDO 2.1 の選択要求

同日の実機検証では FIDO 2.1 対応の YubiKey に Rust から [authenticatorSelection](https://fidoalliance.org/specs/fido-v2.1-ps-20210615/fido-client-to-authenticator-protocol-v2.1-ps-20210615.html#authenticatorSelection) を送った。試験プログラムが同じチャネルの UPNEEDED で一時ファイルを開き、応答後に閉じた。実際の keyveild による通知子の起動、Niri のレイヤー表示、選択成功の応答、通知子の終了を確認した。資格情報の作成・署名・ PIN 入力は行っていない。

## 明示的な確認の通知

`nix develop -c cargo run --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin selection -- /絶対パス/keyveil /dev/hidrawN` は指定した FIDO デバイスに選択要求を送る。対応する keyveild を起動しておく。模擬応答でチャネルと確認の順序を検証した。Niri 実機の専用 daemon で選択要求を送り、DP-2 の通知、選択成功（終了コード 0）、3 秒後の idle を確認した。タッチ後のチェック表示も目視確認した。
