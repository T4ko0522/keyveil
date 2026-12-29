# Keyveil の導入

このリポジトリ全体を参照できる AI エージェントに「install.md に従って Keyveil を導入して」と依頼してください。エージェントは以下の手順を実行してください。

> Keyveil がなくても事前準備まで進められます。AppImage は対象 CPU 向けの配布物とチェックサムを確認してから導入してください。

## 1. 環境を調べる

対象ユーザーの Wayland セッションで作業してください。リンク先はこのファイルと同じリビジョンから読み、`/etc/os-release` の ID と `uname -m` を確認します。次の表にない OS では変更せずに終了してください。

| /etc/os-release の ID | 導入方法 |
| --- | --- |
| [nixos](prompts/distribution/nixos.md) | フル構成（Flake、Home Manager、NixOS モジュール） |
| [arch](prompts/distribution/arch.md) | AppImage |
| [debian](prompts/distribution/debian.md) | AppImage |
| [ubuntu](prompts/distribution/ubuntu.md) | AppImage |
| [fedora](prompts/distribution/fedora.md) | AppImage |

NixOS では Home Manager とシステム構成で Keyveil のリビジョンを揃えます。AppImage では[配布版ごとの制約](prompts/distribution/appimage.md#認可サービスの設定)を確認してください。

どのコンポジターでも[セッション共通の準備](prompts/compositor/common.md)で、表示と認可の条件を機能ごとに確認します。[Sway](prompts/compositor/sway.md)、[Niri](prompts/compositor/niri.md)、[Hyprland](prompts/compositor/hyprland.md) には起動設定と任意の IPC 連携の手順もあります。個別手順がない場合も共通手順で進め、[確認済みの環境と機能](README.md#対応環境)を超える部分は未検証として扱ってください。

環境変数の値、鍵情報、生ログを報告に含めず、パスワードや PIN の入力は利用者の端末や認証画面に任せてください。

## 2. 環境に合わせて導入内容を決める

[認証の準備と連携](prompts/authentication.md)を読み、一般の sudo、AI Sudo、GPG、Git 署名、Git HTTPS、SSH、YubiKey の利用状況を調べてください。通常の `sudo` でのタッチ待ち表示と `sudo -A` でのパスワード入力は独立しています。セキュリティキーは任意です。

**NixOS では最初から[フル構成](prompts/distribution/nixos.md)で進めます。** 構成の選択は求めず、次の連携も含めて導入計画を作ってください。

- 通常の sudo の別名、Polkit、システム全体のパスワード要求への応答、[GNOME Keyring（GCR 4）](docs/phase-11-desktop-auth/desktop-auth.md#導入と復旧)
- YubiKey のタッチ通知、SSH ・ nh ・ age ・ PKCS#11 の各プラグイン
- OpenCode ・ Claude Code のモデル表示、Codex からの nh 呼び出し、AI Sudo の Skill と任意の[実行前フック](docs/phase-10-agent-integration/agents.md#連携のセットアップ)

NixOS では、使わない連携や前提を満たせない連携も実際の Nix 設定に残し、該当するスイッチを明示的に `false` にしてください。理由を変更案に添え、判断できない点だけをまとめて尋ねます。既存の連携を無断で停止しないでください。

AppImage では[全項目を含むユーザー設定](prompts/distribution/appimage.md#ユーザー設定)を使います。使わない機能や追加の準備が必要な機能は `false` のまま残し、利用者が希望し、前提を満たしたものだけを有効にしてください。

[Niri のフォーカスキーと表示先モニター](prompts/compositor/niri.md)はフル構成でも個別に任意です。利用者が指定しなければ設定を追加・変更しません。

ローカルの AI Sudo（CLI、MCP、NixOS の nh）、`sudo -A`、OpenPGP、SSH、Git HTTPS を使う場合は、[NixOS モジュール](prompts/distribution/nixos.md#認可サービスの設定)または [AppImage](prompts/distribution/appimage.md#認可サービスの設定) から導入する認可サービスの条件を確認してください。コンポジターの起動方法に応じて、ユーザー起動なら実行ファイルと所属先、システムサービスなら unit 名と Wayland ソケットを確認します。システム側に導入できない場合は既存の認証先を維持し、常駐・通知などの準備を進めてください。

## 3. Keyveil なしで事前準備する

OS 別、コンポジター別、認証別の手順から事前準備だけを集めてください。既存のパッケージ、設定の管理元、稼働中のエージェントを調べ、不足分と戻し方を提示してください。承認された変更だけを適用し、元の設定とサービスの有効状態を復元できるようにしてください。

1. OS 別の手順で必要なパッケージと設定を用意してください。配布物が未公開でも、要件が確定した項目は進めてください。
2. [セッション共通の準備](prompts/compositor/common.md)で、サービスへの接続と環境変数の引き継ぎを確認してください。該当する場合はコンポジター別の手順も参照してください。
3. 導入対象の認証機能を既存の経路で試してください。未解決の前提は対象機能ごとに記録し、他の準備を続けてください。

事前準備のみの依頼なら、完了した項目と残った項目を報告して終了してください。再開時は既に満たした設定を再作成しないでください。

## 4. Keyveil を導入する

OS 別の配布物と起動方法を確認してください。未提供なら事前準備の結果と再開に必要なものを報告し、ここで止めてください。別の配布方式に切り替えないでください。

表示とセッションの前提が揃ったら、既存の常駐処理との競合を確認し、変更案の承認後に OS 別の手順で本体を導入してください。`systemctl --user is-active keyveild.service` と `keyveil doctor` で[機能ごとの条件](prompts/compositor/common.md#導入後の自動起動とフォーカス)を確認し、条件を満たさない機能の認証先は切り替えないでください。

導入対象の機能に認可サービスが必要なら、手順 2 のリンク先に従い、管理者の承認後に導入してください。AppImage で AI Sudo を使う場合は、[管理者が配置した CLI から出力するユーザー unit](prompts/distribution/appimage.md#計画の確認と導入)に切り替え、`/opt/keyveil/bin/keyveil sudo` を使います。

NixOS では[認可サービスと通知の設定](prompts/distribution/nixos.md#認可サービスの設定)に沿ってシステム設定を先に適用します。システム要求への応答権限、待機ファイル、検出器の変更は影響を説明して承認を得てください。

認可サービスを導入した場合は、必要な再ログインを済ませ、対象ユーザーで[認可用の表示先](prompts/compositor/common.md#認可サービスを使う場合)を確認します。ユーザー起動では `keyveil-display-connect --check`（AppImage は `/opt/keyveil/bin/keyveil-display-connect --check`）が `ok` を返すことを確認してください。`keyveil integrations` で[対象の認可先](prompts/authentication.md#導入後の切り替え)が `socket` になり、表示先の条件も満たすまで、対応するクライアントの切り替えを保留します。

## 5. 連携して検証する

YubiKey で OpenPGP 署名のたびにタッチを求める場合は、[署名スロットの設定と待機通知](prompts/authentication.md#openpgp-と-ssh-のタッチ待ち表示)を確認してください。設定が Off または Cached なら、利用者の同意を得て On に変更してください。

[認証の準備と連携](prompts/authentication.md#導入後の切り替え)に従い、有効にする機能を一つずつ反映してください。一般の sudo を使う場合は、[タッチ待ち表示とパスワード入力の設定・確認](prompts/authentication.md#一般の-sudo-の設定と確認)まで進めてください。

NixOS では[Home Manager の連携設定と動作確認](prompts/distribution/nixos.md#home-manager-の連携設定)に沿って、無効な項目も含めて設定を Home Manager に統合し、サービス、プラグイン、AI エージェントを確認します。確認のために `nh os switch` を実行しないでください。

対象の端末と作業ディレクトリで `keyveil integrations` と `keyveil doctor` を実行してください。終了コードだけでは未設定の連携を見落とすため、有効にした機能ごとに[診断結果](docs/phase-6-desktop/desktop.md#診断)と実際の表示・入力・取消の結果を分けて報告してください。失敗時は該当する変更を戻し、従来の経路が使えることを確認してください。
