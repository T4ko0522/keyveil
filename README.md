<p align="center">
  <img src="assets/keyveil-header.svg" width="540" alt="Keyveil">
</p>

# Keyveil

Keyveil は Linux の Wayland 環境で、sudo、GPG、SSH から委譲された認証要求を共通のオーバーレイにまとめます。画面上部で認証を求めている操作を確認し、パスワードやパスフレーズを入力できます。認可移行後の実機での YubiKey 操作は未検証です。sudo のタッチ待ちの通知には、認証元が提供する[待機ファイルの設定](docs/phase-3-daemon/daemon.md)が必要です。

Keyveil 経由で AI Sudo、通常の `sudo -A`、OpenPGP、SSH、Git HTTPS を使うには [NixOS の認可サービス](prompts/distribution/nixos.md#認可サービスの設定)が必要です。Home Manager や AppImage だけではこれらの操作は拒否されます。セキュリティキーは任意です。

一般の sudo でパスワードを入力するには、`sudoAskpass` を有効にして `sudo -A` を使います。Home Manager で管理する Bash、Zsh、Fish では、[sudoAlias](docs/phase-6-desktop/desktop.md#端末での-sudo) でローカルの Wayland 対話時に `-A` を省略できます。[実機での検証状況](docs/phase-6-desktop/README.md)も確認してください。

[仕様書](spec.md) · [開発状況](docs/implementation.md) · [環境別の検証範囲](docs/phase-7-compatibility/compatibility.md#検証範囲)

## NixOS で Home Manager から導入する

単独で Home Manager を使っている場合は、既存の `flake.nix` に次の入力を追加します。

```nix
inputs.keyveil.url = "github:T4ko0522/keyveil";
```

`outputs` の引数に `keyveil` を追加し（例：`outputs = { nixpkgs, home-manager, keyveil, ... }:`）、対象ユーザーの `homeManagerConfiguration` の `modules` に次の 2 項目を追加します。既存の `./home.nix` などは残してください。

```nix
modules = [
  ./home.nix
  keyveil.homeManagerModules.default
  { services.keyveil.enable = true; }
];
```

`home-manager switch` で適用し、Wayland セッションで `keyveil doctor` を実行します。この構成で本体と常駐サービスが有効になります。[認証連携](docs/phase-6-desktop/desktop.md#home-manager-の個別設定)は必要なものだけ有効にしてください。

ツールごとの[プラグイン](plugin/README.md)も選べます。[SSH プラグイン](plugin/ssh/README.md)を有効にすると、登録済みの `ssh user@別名` で接続完了まで表示できます。[nh プラグイン](plugin/nh/README.md)では、ローカルの `nh os switch` で適用前にパッケージ差分を確認できます。

### バイナリキャッシュを利用する（任意）

`x86_64-linux` の標準パッケージは、ビルド結果がキャッシュにあればダウンロードできます。`nix.t4ko.pet` の署名鍵を信頼する場合は、初回の `home-manager switch` の前に次の設定を NixOS のシステム構成に追加して反映してください。この鍵の信頼は Keyveil 以外のパッケージにも及びます。

```nix
{
  nix.settings = {
    extra-substituters = [ "https://nix.t4ko.pet" ];
    extra-trusted-public-keys = [
      "nix.t4ko.pet-1:0eRO18L1/5diWYWboKKPTejQGhGCHNITwELiUaX7Kps="
    ];
  };
}
```

## ライセンス

Copyright 2026 T4ko0522

Keyveil 本体は [Apache License 2.0](LICENSE) で配布します。同梱のフォントやアイコンには、それぞれのライセンスが適用されます。
