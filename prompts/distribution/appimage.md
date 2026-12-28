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

AppImage は認可サービスを設置しません。単独導入では `keyveil integrations` で [5 つの認可先](../../docs/phase-6-desktop/desktop.md#診断)が `unavailable` になります。既存の Pinentry、AskPass、署名、SSH、Git の URL 設定を維持してください。認可を必要とするクライアントのリンクを作成しても、サービスがなければ操作は拒否されます。

復旧時は今回追加したユーザーサービスを停止し、以前の unit と実行ファイルを戻して `systemctl --user daemon-reload` を実行します。元の有効状態を復元して、今回作成したリンクと配布物だけを削除してください。
