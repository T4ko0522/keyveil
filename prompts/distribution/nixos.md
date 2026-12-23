# NixOS

Keyveil は対象ユーザーの Home Manager だけで導入します。パッケージの追加と `keyveild.service` の自動起動は Home Manager が管理します。Keyveil の NixOS モジュールは不要です。

## Keyveil を使わない事前準備

既存の Home Manager の管理方法を確認してください。Flake で管理している場合、単独構成ではユーザーの Flake を、NixOS 組み込み構成ではシステムの Flake を使います。既存の `home.stateVersion` は維持してください。

この手順は Flake を使用します。既存の Home Manager が Flake を使っていない場合は、既存の設定を引き継ぐ移行案を提示し、承認後に移行してください。同じユーザーを単独構成と NixOS 組み込み構成で二重に管理しないでください。

Home Manager が未導入なら、[公式の単独構成例](https://nix-community.github.io/home-manager/nix-flakes/standalone.html)に従い、利用中の NixOS リリースに対応する nixpkgs と Home Manager でユーザーの Flake を用意してください。システム構成の Flake 化は不要です。Flakes が無効なら、変更案の承認後に[Flakes を有効化](https://wiki.nixos.org/wiki/Flakes#Enabling_flakes_permanently)してください。

選択した機能の不足分だけを追加してください。Git は Home Manager の `programs.git.enable`、GPG は `programs.gpg.enable` と `services.gpg-agent.enable`、SSH クライアントは `home.packages = [ pkgs.openssh ];`、YubiKey の管理ツールは `pkgs.yubikey-manager` が候補です。既存の SSH エージェントを確認してから、必要なら Home Manager の `services.ssh-agent.enable` を利用してください。PC/SC を使う構成では NixOS の `services.pcscd.enable` を検討してください。sudo は既存の NixOS の `security.sudo` 構成を確認してください。対象リビジョンのオプションを評価してから適用し、鍵の生成や PAM の変更は選択機能の手順に従ってください。

既存の構成評価と適用方法を使い、ユーザーの Home Manager activation、systemd ユーザーマネージャー、D-Bus、logind の利用可否を確認してください。この事前準備は Keyveil の配布状況とは独立して実施できます。

## Keyveil の導入

Home Manager を管理する Flake に次の入力を追加してください。

```nix
inputs.keyveil.url = "github:T4ko0522/keyveil";
```

導入するリビジョンに対象アーキテクチャの `packages.<system>.default` と `homeManagerModules.default` があることを確認してください。不足していれば、完了した事前準備と残りの作業を報告してください。

Flake の `outputs` で入力全体を `inputs` として受け取ります（例：`outputs = inputs@{ nixpkgs, home-manager, ... }:`）。単独構成では、対象ユーザーの `homeManagerConfiguration` の `modules` に Keyveil を追加してください。既存のモジュールは残します。

```nix
modules = [ ./home.nix inputs.keyveil.homeManagerModules.default ];
```

NixOS 組み込み構成では、対象ユーザーの `home-manager.users.<ユーザー名>.imports` に `inputs.keyveil.homeManagerModules.default` を追加します。

どちらの構成でも、対象ユーザーの Home Manager 設定（通常は `home.nix`）で本体を有効にしてください。

```nix
{
  services.keyveil.enable = true;
}
```

既存の方法で構成を評価・適用してください。unit は手動で重複登録しないでください。本体の起動と診断を確認した後に、選択された[個別連携](../../docs/phase-6-desktop/desktop.md#home-manager-の個別設定)だけを追加してください。復旧時は今回の設定とロックファイルの差分だけを戻し、再適用してください。
