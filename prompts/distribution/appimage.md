# AppImage 共通手順

## Keyveil を使わない事前準備

OS 別のパッケージ表から、利用者が選んだ機能に必要な未導入パッケージだけを選んでください。既存のサービスやエージェントの提供元を調べ、変更案の承認後に導入してください。管理者権限が必要な場合は実行内容を説明し、利用環境で指定された承認手順に従ってください。

この配布版にはフォントを同梱し、共有ライブラリはホストのものを使います。対象 CPU とビルド元（CI は Debian 12）の glibc 互換性を確認し、[表示環境の前提](../../docs/phase-7-compatibility/compatibility.md#機能ごとに残る依存)に従って libwayland-client、libxkbcommon、Fontconfig、Vulkan ローダーの不足分を OS のパッケージで補ってください。glibc が非互換ならシステムライブラリを置き換えず、対応ビルドが必要であることを報告してください。

[AppImage の FUSE 案内](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)に沿って、`/dev/fuse` の有無と実行ユーザーのアクセス権を確認してください。FUSE 2 の追加は配布版で必要と確認できるまで保留し、必要な場合は OS 別の候補を使って既存の FUSE 3 を維持してください。

## Keyveil の導入

[公式リリース](https://github.com/T4ko0522/keyveil/releases)または利用者が指定した信頼できるビルドから、対象 CPU の AppImage と同名の `.sha256` を取得してください。両方が揃わなければ事前準備の結果を報告して中断してください。以下は x86_64 の新規導入例です。既存ファイルがある場合は上書きせず、管理元と復旧方法を確認してください。

```sh
sha256sum -c Keyveil-x86_64.AppImage.sha256 &&
install -Dm755 Keyveil-x86_64.AppImage "$HOME/.local/bin/Keyveil.AppImage"
```

検証と配置に成功したら、同じディレクトリで必要な名前から本体へのシンボリックリンクを作成してください。CLI とデーモンには次の 2 つが必要です。

```sh
cd "$HOME/.local/bin" &&
ln -s Keyveil.AppImage keyveil &&
ln -s Keyveil.AppImage keyveild
```

`~/.local/bin` が対象セッションの PATH にあることを確認してください。`keyveil export systemd` の出力を確認してから[ユーザーサービスを有効化](../../docs/phase-6-desktop/desktop.md#home-manager-を使わない場合)してください。常駐サービスは権限昇格を禁止したまま一時展開して起動します。展開先に実行権限と空き容量が必要です。

[認証連携](../authentication.md#導入後の切り替え)も選択したヘルパー名で同様にリンクを作り、リンクの絶対パスを設定してください。`keyveil export git-signing` は OpenPGP と SSH の設定を一緒に出力するため、`keyveil-gpg` と `keyveil-ssh-keygen` の両方のリンクが必要です。一時マウント先を設定に保存しないでください。

FUSE を使えない場合、Git を起動する環境にも `APPIMAGE_EXTRACT_AND_RUN=1` を指定してください。Git の署名プログラム欄には固定リンクのパスだけを設定します。

復旧時は認証先を元に戻してから今回追加したサービスを停止し、旧版とサービスの有効状態を復元してください。
