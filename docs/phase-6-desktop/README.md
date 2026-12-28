# Phase 6　デスクトップ統合

[同梱プラグイン](../../plugin/README.md) の設定と切り替えを実装。Nix なしの Debian 12（x86_64）で AppImage を展開実行し、SSH ・ age ・ PKCS#11 の個別の有効化と解除、nh の適用拒否と既存リンクの維持を確認。配布テスト 3 件、模擬トークンによる PIV ・ PKCS#11 の 7 件が成功。実機認証と FUSE 起動は未確認。

[一般の sudo のエイリアス #99](https://github.com/T4ko0522/keyveil/issues/99) を[Home Manager](desktop.md#端末での-sudo) に追加。Bash、Zsh、Fish で各 14 条件を検証し、ローカルの Wayland 対話時だけ有効になることと、既存の定義を保つことを確認した。実際の sudo は起動していない。

[Git SSH 署名の診断 #67](https://github.com/T4ko0522/keyveil/issues/67) を修正。SSH と OpenPGP の設定を分け、リポジトリ側の上書きと解除を含む 4 件で、選択した署名プログラムと設定元の表示を確認した。

2026-12-25、[Niri 実機で配布版を検証](hardware.md)。署名、SSH 接続、age 復号、PKCS#11 ログイン、AI Sudo、ユーザー向け systemd 要求を確認。システム全体向け systemd 要求は再ログイン後に確認する。

[Home Manager での設定ファイル生成 #53](https://github.com/T4ko0522/keyveil/issues/53) を実装。別々のモジュールで指定した表示先とタッチ待機を統合し、生成した [config.toml](desktop.md#configtoml) が `keyveil config check` を通ることを確認した。無効時・設定なしの場合は既存のファイル管理に干渉しない。実機には未適用。

Git の SSH 署名プログラム `keyveil-ssh-keygen` を配布と設定に追加。OpenPGP と SSH の program を併記し、署名形式と自動署名は既存設定に従う。Home Manager の設定 8 通り、配布元の収録、通常配置と AppImage の設定出力を対象に確認した。パッケージ全体のビルドは未検証。

Home Manager に `inputs.keyveil.homeManagerModules.default` を読み込み、`services.keyveil.enable = true;` で常駐処理を有効にする。認証連携は [個別設定](desktop.md) から選ぶ。

desktop の第 403 世代で [Home Manager への移行](../adr/0002-host-integration.md) を確認した。署名指定を退避し、待機要求がない状態で一時サービスを停止した。共有ソケットの消失後に配布版を再起動し、単独稼働、待機 0 件、Git の署名先を確認した。移行後の実署名は未検証。

Home Manager でサービスと Git ・ sudo の設定の全 8 通りを評価し、無効時に既存設定が維持されることも確認した。一時ソケットで両経路の表示待ち中に応答先が切断されると要求が終了し、表示拒否時に `git credential fill` が認証情報を返さないことを確認した。両方の AskPass について、[隔離 Sway での入力・取消・復旧](desktop.md#移行前の-askpass-の隔離検証)を確認した。実機の認証元との連携は未検証。

- [作業項目と完了条件](desktop.md)
- [関連する製品仕様](../../spec.md)

## 追加機能の実装計画

- [Phase 2 表示・操作と秘密入力の補助](../phase-2-overlay/overlay.md#追加の実装計画)
- [Phase 3 状態購読・抜き忘れ通知・設定管理](../phase-3-daemon/daemon.md#状態購読と設定)
- [Phase 4 AI Sudo ・実行前プレビュー・履歴集計](../phase-4-agent-sudo/agent-sudo.md#追加の実装計画)
- [Phase 6 デスクトップ連携と診断](desktop.md#状態連携と操作支援)

隔離したセッション D-Bus で初回取得、変更通知、再接続、書き込みと操作の拒否を確認した。隔離した Sway と mako で待機通知の表示、待機終了時の消去、設定で無効にした後の再送防止を再確認した。

[追加認証の PoC](../poc/p16-desktop-agents/summary.md) で、実 Polkit の登録競合と systemd のシステム全体向け要求を隔離検証した。使い捨て VM では一般ユーザー 2 人の認証成功と別ユーザーのパスワードの拒否を確認した。

Polkit と systemd のユーザー向け Password Agent の本体統合に着手。認証元の取消と接続断を表示待ちから応答確定まで監視し、隔離環境で検証する。

表示待ちの切断と応答確定時の取消を含む表示関連 17 件、Home Manager の設定評価 5 件が成功。Polkit の認証元消失と複数候補からの選択時に、取消後も処理が続かないことを確認する。

systemd のユーザー要求を本体に接続し、[表示待ちでの取消と次の要求への復帰](../poc/p16-desktop-agents/implementation.md#本体の-systemd-ユーザー要求)を確認した。システム全体向けの権限を付与せず、表示条件を満たせない Silent 要求は対象外とした。

Polkit の登録、UID 選択、認証会話と取消を実装。隔離 D-Bus を含む 4 件が成功し、送信元と cookie の照合を確認した。認証元の消失時は要求を失効させ、候補選択を取り消すと要求全体を終了する。Keyveil の画面と実 PAM を通した認証は未検証。

[起動済みの Authority に登録できない問題 #44](https://github.com/T4ko0522/keyveil/issues/44) を修正。所有者がいない場合に限って起動を要求する。[専用バスで登録と認証元消失時の終了](../poc/p16-desktop-agents/implementation.md#本体の-polkit-登録と認証元の終了)を確認した。

systemd Password Agent の [入力表示・取消・競合・ロック後の復帰](../poc/p16-desktop-agents/implementation.md#隔離-sway-での入力と中断) と [システム全体の要求への応答権限](../poc/p16-desktop-agents/implementation.md#本体のシステム全体向け応答) を隔離検証した。[個別設定](desktop.md#systemd-password-agent) は既定で無効。実機への適用は行っていない。

[画面を閉じた後も警告が続く問題 #51](https://github.com/T4ko0522/keyveil/issues/51) は、監視と入力画面のプロセスを分けて解消。隔離 Sway で後続の要求への応答と警告の停止を確認した。
