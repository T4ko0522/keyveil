# PoC 一覧

P0 は関連する設計の確定前、P1 は該当機能の実装前、P2 は対応環境の拡張時に検証する。優先度とフェーズ番号は独立している。

項目名から結論と制約、手順から検証方法と実測を確認できる。各項目は検証当時の記録。Pinentry ・ AskPass の直接起動や systemd のユーザー要求など、現行の本体では利用できない経路を含む。認可移行後の検証は [Phase 8](../phase-8-security/README.md) を参照する。

| ID | 検証項目 | 優先度 | 前提 | 状態 | 検証 |
| --- | --- | --- | --- | --- | --- |
| P01 | [Rune と Nix](p01-rune-nix/summary.md) | P0 | なし | ネイティブ起動確認済み | [手順](p01-rune-nix/implementation.md) |
| P02 | [Layer Shell](p02-layer-shell/summary.md) | P0 | P01 | 実機で再接続後の復帰を確認 | [手順](p02-layer-shell/implementation.md) |
| P03 | [入力透過とフォーカス](p03-input-region/summary.md) | P0 | P02 | 部分検証 | [手順](p03-input-region/implementation.md) |
| P04 | [表示完了と起動順序](p04-presentation/summary.md) | P0 | P02 | 隔離 VM で表示権の最終確認と文字選択が重なったときの起動保留を確認 | [手順](p04-presentation/implementation.md) |
| P05 | [sudo の実行と取消](p05-sudo-lifecycle/summary.md) | P0 | なし | VM で昇格、PAM 応答待ちと起動前後の取消、nh の構成切り替えを確認 | [手順](p05-sudo-lifecycle/implementation.md) |
| P06 | [sudo 認証キャッシュ](p06-sudo-cache/summary.md) | P0 | P05 | VM で CLI と MCP 間の再利用を確認 | [手順](p06-sudo-cache/implementation.md) |
| P07 | [YubiKey タッチ検出](p07-touch/summary.md) | P0 | なし | sudo と OpenPGP ・ SSH は実機確認、U2F ・ HMAC は模擬検出器で検証 | [手順](p07-touch/implementation.md) |
| P08 | [エージェント識別](p08-agent-identity/summary.md) | P1 | なし | 実 CLI と模擬 API で部分検証 | [手順](p08-agent-identity/implementation.md) |
| P09 | [Rune アニメーション](p09-animation/summary.md) | P1 | P02 | 隔離 Sway で開閉時の幅と伸縮中のクリック配送を確認 | [手順](p09-animation/implementation.md) |
| P10 | [Rune 秘密入力](p10-secret-input/summary.md) | P1 | P01 | 入力・応答領域の消去と隔離 VM での 9 経路の要求間分離を確認 | [手順](p10-secret-input/implementation.md) |
| P11 | [Pinentry と残り試行回数](p11-pinentry/summary.md) | P1 | P10 | 模擬回数で入力停止を検証。実際の GnuPG の案内は表示のみ | [手順](p11-pinentry/implementation.md) |
| P12 | [画面ロックとセッション](p12-session-lock/summary.md) | P0 | なし | 実ロック・サスペンドで通知終了を確認 | [手順](p12-session-lock/implementation.md) |
| P13 | [起動速度と常駐負荷](p13-performance/summary.md) | P1 | P09 | 360 Hz 実機で幅別の負荷を比較、隔離 Pinentry で CPU 競合と実行ファイルの先読みを計測 | [手順](p13-performance/implementation.md) |
| P14 | [ログと秘密情報の分離](p14-logging/summary.md) | P0 | なし | 拒否・受理・返却・取消・切断を実 journal で確認 | [手順](p14-logging/implementation.md) |
| P15 | [複数コンポジター互換性](p15-compatibility/summary.md) | P2 | P02 ・ P03 ・ P04 ・ P12 | 部分検証 | [手順](p15-compatibility/implementation.md) |
| P16 | [デスクトップ認証エージェント](p16-desktop-agents/summary.md) | P1 | P10 | systemd ・ Polkit と GCR を隔離検証。製品は systemd のシステム要求と GCR 4 に対応 | [手順](p16-desktop-agents/implementation.md) |
| P17 | [認可サービスの信頼境界](p17-broker/summary.md) | P0 | P04 ・ P10 ・ P12 | NixOS の隔離 VM で専用 UID の分離、許可の一回性と失効を確認 | [手順](p17-broker/implementation.md) |
| P18 | [AI Sudo の表示セッション](p18-sudo-display/summary.md) | P0 | P04 ・ P12 ・ P17 | Niri ・ Sway ・ Labwc で本体の AI Sudo、専用 UID の提示、ロックと再ログインによる失効を確認 | [手順](p18-sudo-display/implementation.md) |
| P19 | [Pinentry の依頼元](p19-managed-agent/summary.md) | P1 | P11 ・ P17 | 署名・復号、キャッシュ、失効、模擬タッチ待機、PC/SC の接続制限と仮想カードでの Git 署名を確認 | [手順](p19-managed-agent/implementation.md) |
| P20 | [常時監視を使わない表示先の照合](p20-session-controller/summary.md) | P0 | P18 | 状態ファイルを使う方式は不採用。比較試験は終了 | [記録](p20-session-controller/implementation.md) |
| P21 | [logind 拡張](p21-logind-controller/summary.md) | P0 | P20 | OS の変更を必要とするため撤回 | [記録](p21-logind-controller/implementation.md) |
| P22 | [ユーザー起動の Wayland 表示先](p22-user-wayland/summary.md) | P0 | P18 | Niri と Sway で追加権限なしの照合・提示・失効を確認。制御権の証明は対象外 | [手順](p22-user-wayland/implementation.md) |
