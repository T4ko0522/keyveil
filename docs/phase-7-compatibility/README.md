# Phase 7　対応環境の拡張

[署名と常駐用の設定出力](../phase-6-desktop/desktop.md#home-manager-を使わない場合)を追加し、Git の優先設定とコンポジターの競合を診断できるようにした。設定の読み戻し、unit の検証、Niri の実セッション照会と隔離環境での失効試験に成功。実機の設定は未変更。

[隔離した Hyprland での検証](../poc/p15-compatibility/implementation.md) で全画面判定、ホバー時の入力先、連続する AskPass での[同一座標の再クリック](https://github.com/T4ko0522/keyveil/issues/40)を確認した。物理入力は未検証。

ホストコマンドの実行、logind の接続情報、コンポジターの選択、Nix ラッパーの識別、Rune の入力制御をそれぞれ集約した。実機での切り替えと追加環境の確認は [移行判断](../adr/0002-host-integration.md) に残した。

- [作業計画と検証範囲](compatibility.md)
- [関連する製品仕様](../../keyveil-spec.md)

[再レビューで見つかった問題](https://github.com/T4ko0522/keyveil/issues/38) を修正し、配布先選択、診断、接続先、実行元判定を再検証した。ホストの PATH を引き継がない開発シェルでセッションと通知、隔離 Sway で SSH AskPass の失効を確認した。

追加候補の[経路別評価](compatibility.md#追加候補の経路別評価)に着手し、実装と一次資料を照合した。資料調査では入力経路と不足する接続点を整理した。WebAuthn の外部要求検出、他社キーと各アプリの動作は未検証。次は対象アプリを決めて要求・取消・切断を隔離検証する。
