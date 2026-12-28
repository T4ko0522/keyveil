# NixOS

本体と `keyveild.service` は対象ユーザーの Home Manager で管理します。AI Sudo と秘密入力を伴う操作には、別途 [NixOS の認可サービス](#認可サービスの設定)が必要です。両モジュールで同じリビジョンを使ってください。

## Keyveil を使わない事前準備

既存の Home Manager の管理方法を確認してください。Flake で管理している場合、単独構成ではユーザーの Flake を、NixOS 組み込み構成ではシステムの Flake を使います。既存の `home.stateVersion` は維持してください。

この手順は Flake を使用します。既存の Home Manager が Flake を使っていない場合は、既存の設定を引き継ぐ移行案を提示し、承認後に移行してください。同じユーザーを単独構成と NixOS 組み込み構成で二重に管理しないでください。

Home Manager が未導入なら、[公式の単独構成例](https://nix-community.github.io/home-manager/nix-flakes/standalone.html)に従い、利用中の NixOS リリースに対応する nixpkgs と Home Manager でユーザーの Flake を用意してください。Flakes が無効なら、変更案の承認後に[Flakes を有効化](https://wiki.nixos.org/wiki/Flakes#Enabling_flakes_permanently)してください。

選択した機能に必要な Git、GnuPG、OpenSSH、sudo の既存設定を調べてください。デスクトップの agent と鍵は専用サービスに引き継がれません。鍵の作成や移動、sudoers と PAM の変更はこの手順では行いません。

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

既存の方法で構成を評価・適用し、`keyveil doctor` で常駐と表示環境を確認してください。unit を手動で重複登録しないでください。

## 認可サービスの設定

対象は固定 UID を持つ 1 ユーザーのローカルセッションです。コンポジターがそのユーザーの権限でシステムサービスの `MainPID` として動作し、logind でセッションが有効かつ未ロックである必要があります。ユーザーサービスやログインシェルから起動したコンポジターだけでは要件を満たしません。

NixOS の `modules` に `inputs.keyveil.nixosModules.default` を追加します。次は 5 経路を使う場合のシステム側の例です。ユーザー名、既存のサービス名、ソケットの絶対パスと登録先を実環境に合わせ、使わない項目は省いてください。

```nix
let
  display = {
    user = "alice";
    compositorUnit = "desktop-compositor.service";
    waylandSocket = "/run/desktop-compositor/wayland-0";
  };
in
{
  services.keyveil = {
    enable = true;
    sudoBroker = display // { enable = true; };
    credentialBroker = display // {
      sudo.enable = true;
      openpgp.enable = true;
      ssh = {
        enable = true;
        keys = [ "main" ];
        destinations.work = {
          host = "ssh.example.org";
          user = "alice";
          identity = "main";
        };
      };
      git = {
        enable = true;
        repositories = [ "https://git.example.org/team/project.git" ];
      };
    };
  };
}
```

コンポジターの起動時に、利用する専用ユーザーだけにソケットへの接続と親ディレクトリの通過を許可してください。AI Sudo は `keyveil-sudo`、通常の sudo は `keyveil-sudo-input`、ほかは `keyveil-gpg`、`keyveil-ssh`、`keyveil-git` です。ユーザーのランタイムディレクトリ全体を公開しないでください。

[OpenPGP](../../docs/phase-5-credentials/credentials.md#認証元との接続) と [SSH](../../docs/phase-5-credentials/credentials.md#ssh-の応答先) の鍵は専用の保管先で管理し、秘密鍵を Nix ストアに含めないでください。Git HTTPS は[登録したリポジトリ](../../docs/phase-6-desktop/desktop.md#git-https-の認証先)だけが対象です。

構成の適用後、対象ユーザーの `keyveil integrations` で利用する[各ソケット](../../docs/phase-6-desktop/desktop.md#診断)が `socket` になることを確認し、[個別連携](../authentication.md#導入後の切り替え)を有効にしてください。ソケットだけでは表示・認証を確認できません。

## 元の構成に戻す

進行中の処理を終了し、先に Home Manager の連携と手動設定を戻します。手動で指定した Git の `keyveil::` 付き URL を元に戻し、端末やアプリを開き直してください。NixOS の今回の設定を戻して再適用し、撤去した経路が `unavailable` になり、従来の認証手段が使えることを確認します。専用の鍵は自動削除されません。保管先の所有者とアクセス権を確認し、不要になった表示用のアクセス許可も取り消してください。
