# Keyveil のプラグイン

AppImage と標準の Nix パッケージは SSH、age、PKCS#11 を同梱する。NixOS 版には nh も含む。すべて既定で無効。使う機能の認可サービスや鍵は先に設定する。

- [普段の ssh で接続完了を表示する](ssh/README.md)
- [age と agenix の YubiKey 認証](age/README.md)
- [PIV ・ PKCS#11 の PIN 入力とタッチ通知](pkcs11/README.md)
- [nh のローカルシステム切り替え](nh/README.md)

## Nix で同梱するプラグインを選ぶ

NixOS で age と nh だけを同梱する場合は、Flake の `inputs` と `pkgs` が参照できる場所で、NixOS と Home Manager の両方に次のパッケージを指定する。

```nix
services.keyveil.package = inputs.keyveil.packages.${pkgs.stdenv.hostPlatform.system}.default.override {
  bundledPlugins = [ "age" "nh" ];
};
```

`bundledPlugins` は `ssh`、`age`、`pkcs11`、`nh` から選ぶ。一般 Linux 用の `.linux` では `nh` を指定できない。空リストなら同梱せず、指定を省くと標準構成になる。SSH 署名など本体も使う OpenSSH は `ssh` を外しても残る。

同梱内容を変えると、標準版がキャッシュにあっても本体のビルドが必要になる場合がある。[依存とサイズの比較](../docs/phase-7-compatibility/compatibility.md#nix-のプラグイン同梱と依存)を参照。

この例で両方を使うユーザーは、Home Manager で次の設定を追加する。パッケージから外すときは該当する `enable` も無効にする。

```nix
services.keyveil.settings.plugins = {
  age.enable = true;
  nh.enable = true;
};
```

## 有効化と解除

`${XDG_CONFIG_HOME:-$HOME/.config}/keyveil/config.toml` に使う機能を指定する。次は標準パッケージで SSH だけを有効にする例。

```toml
[plugins]
ssh.enable = true
age.enable = false
pkcs11.enable = false
nh.enable = false
```

手動で管理する場合は、シェルの起動設定で次のディレクトリを PATH の先頭に追加する。

```sh
export PATH="${XDG_DATA_HOME:-$HOME/.local/share}/keyveil/current/bin:$PATH"
```

設定変更後と本体更新後に `keyveil plugins apply` を実行する。[AppImage](../prompts/distribution/appimage.md#任意のプラグイン) ではユーザー側の `~/.local/bin/keyveil` を使う。作成されるリンクは AppImage 本体を指す。無効にするには項目を削除するか `false` にして再適用する。未対応の機能を有効にした場合は変更を適用しない。反映後は新しい端末で `command -v ssh` などを使って優先順位を確認する。

`keyveil plugins list` は設定とリンクの状態を表示する。`pending` は未反映、`unsupported` は使用中の配布物で非対応を示す。`active` はリンクが有効な状態で、認証の成功までは確認しない。

Home Manager は PATH の追加と適用を行う。従来の `services.keyveil.plugins.<名前>.enable` は `services.keyveil.settings.plugins.<名前>.enable` に移し、個別の `package` 指定は削除する。設定を手動管理する場合は `settings` を省略する。手動で SSH プラグインを有効にするときは、エイリアスが優先されるため Home Manager の `sshAskpass` は無効にする。

## 昇格用の Provider プラグイン

導入したツールが昇格を求めたときだけ起動する。拡張は `plugin/<ツール名>/` に Rust パッケージとして置く。昇格用の実行ファイルは [Plugin](../crates/cli/src/plugin.rs) と [ProviderAdapter](../crates/agent/src/preview.rs) を実装し、`keyveil_cli::plugin::run` に渡す。

1. ツール固有の入口が呼び出し元、対応する引数、適用先を検査し、実行する絶対パスと引数列を確定する。
2. Keyveil が要求 ID と作業場所を含む照合情報を作る。Provider はその要求に対応するツールの起動引数とパッケージ差分を表示用に返す。実行コマンドや認証方針は変更できない。
3. 専用の表示サービスが実際に昇格するコマンドを表示し、元のコマンドを差分欄に添える。表示・取消・起動は AI Sudo と同じ処理を使う。AI Sudo のキャッシュ設定は使わず、毎回 sudo と PAM に認証を委ねる。表示用の引数と差分を共通 IPC や履歴に渡さない。

プラグインは実行元と同じユーザーの権限を持つ。信頼できる配布物だけを導入する。
