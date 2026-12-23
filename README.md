<p align="center">
  <img src="assets/keyveil-header.svg" width="540" alt="Keyveil">
</p>

# Keyveil

Keyveil は Linux の Wayland 環境で、sudo、GPG、SSH から委譲された認証要求を共通のオーバーレイにまとめます。画面上部で認証を求めている操作を確認し、パスワードやパスフレーズを入力できます。YubiKey の PIN も入力できます。タッチ待ちの通知には、認証元が提供する[待機ファイルの設定](docs/phase-3-daemon/daemon.md)が必要です。

連携は個別に有効にでき、セキュリティキーがなくても使えます。一般の sudo でパスワードを入力するには、[sudoAskpass を有効にして](docs/phase-6-desktop/desktop.md) `sudo -A` を使います。[実機での検証状況](docs/phase-6-desktop/README.md)も確認してください。

[仕様書](keyveil-spec.md) · [開発状況](docs/implementation.md)
