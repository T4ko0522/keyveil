# Phase 10　AI エージェント統合

[Home Manager 連携 #123](https://github.com/T4ko0522/keyveil/issues/123) で Claude Code ・ Codex ・ OpenCode の[設定](agents.md#連携のセットアップ)を追加。隔離環境で再適用時の重複がなく、解除後も利用者の登録が残ることを確認した。クライアントでの対話的な信頼確認は未検証。

[Home Manager の `home.file` で Pi の拡張を登録・解除](../phase-7-compatibility/compatibility.md#実行前フックの配布と登録)し、登録中だけ疑似 sudo を拒否することと、他の拡張が残ることを確認した。

[中断後の復旧と診断 #88](https://github.com/T4ko0522/keyveil/issues/88) と[利用者のフックの誤削除 #94](https://github.com/T4ko0522/keyveil/issues/94) を修正。4 ハーネスで実 CLI を強制終了し、初回登録 8 条件と更新・解除 16 条件で再試行と利用者の登録の保護を確認した。同じ PID での再試行と退避先の衝突も試験した。

[設定更新の競合 #84](https://github.com/T4ko0522/keyveil/issues/84) を修正。Claude Code と Codex で直接保存とファイル置換を各 20 回試し、全 80 回で利用者の変更を保持した。置換前から開いていたファイルへの遅い保存は[退避先](agents.md)に残ることを確認した。

[FUSE なしでの AppImage フック起動失敗 #92](https://github.com/T4ko0522/keyveil/issues/92) を修正。隔離した最小 AppImage で Claude Code ・ Codex の登録コマンドと実 OpenCode ・ Pi の拒否を確認。4 種類で特殊文字を含む配置先、旧登録の更新・解除、中断後の復旧を検証した。

[引用した直接要求の判定漏れ #90](https://github.com/T4ko0522/keyveil/issues/90) を修正。引用された実行ファイル名や単一引用符内の文字列を含む直接の昇格要求を拒否し、変数展開や複合コマンドはハーネスの判断に委ねることを確認した。

[配置変更後の再登録 #85](https://github.com/T4ko0522/keyveil/issues/85)、[パスの引用 #86](https://github.com/T4ko0522/keyveil/issues/86)、[診断の中断 #87](https://github.com/T4ko0522/keyveil/issues/87) を修正。一時 HOME で 4 種類の配置先更新、編集済み登録の保護、空白や日本語を含む AppImage 相当の固定リンク、設定先が不正な場合の診断継続を確認した。

閉域の Claude Code で[拒否後の同じ操作の再試行と通常操作への復帰](agents.md#拒否後の再試行)を確認。疑似 sudo は 2 回とも実行されず、続く通常操作は成功した。既存の 13 条件と MCP の拒否も再検証した。

Pi 1.10.0 の拡張登録・解除を追加。[閉域の実 Pi](agents.md#pi-の閉域検証)で拡張の読込、直接昇格の拒否、通常操作、解除後の実行を確認した。設定先の環境変数は絶対パスを尊重し、相対パスを拒否する。プロセス試験 8 件が成功。

Codex と OpenCode の実行前フック、CLI による登録・解除を追加。[閉域の実ハーネス](agents.md#codex-と-opencode-の閉域検証)で直接の昇格要求の拒否と通常操作の継続を確認した。設定試験 5 件が成功。

[全フック無効時の解除失敗 #70](https://github.com/T4ko0522/keyveil/issues/70) を修正。解除時だけ無効設定を許し、利用者の設定とフックを保持する。設定試験 4 件とプロセス試験 2 件が成功。

[bwrap の不足 #71](https://github.com/T4ko0522/keyveil/issues/71) を修正。開発シェルに bubblewrap を追加し、ホストの PATH を引き継がず起動できた。隔離環境での有効化・解除を含む Home Manager の試験 3 件が成功。

[AppImage 版フックの一時パス #66](https://github.com/T4ko0522/keyveil/issues/66) を固定リンクに変更。一時 HOME で登録・解除と別の配布物へのリンクの拒否を確認し、Debian で AppImage からの登録も検証した。

[Claude Code の実行前フックと設定](agents.md)は部分検証済み。[設定の前提漏れ](https://github.com/T4ko0522/keyveil/issues/59)を修正し、閉域の実ハーネスで 13 条件、Home Manager で有効化と解除後の利用者設定の保持を確認した。対話時の信頼確認・取消と、実モデルによる別経路の再試行は未検証。
