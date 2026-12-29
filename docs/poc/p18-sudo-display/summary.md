# P18　AI Sudo の表示セッション

システムサービスの headless Sway と、SDDM からユーザーが起動する Niri ・ Sway ・ Labwc で、専用 UID の Rune UI が時刻付きの提示通知を受け取った。別の実行ファイルのソケットを拒否し、logind のロック要求で処理中の照合が失効した。[手順と実測](implementation.md)

ユーザー起動では [P22](../p22-user-wayland/summary.md) の方式を本体に採用した。Niri と Sway は自動設定を使い、Labwc は実行ファイルと所属先を明示した。3 環境ともソケット番号の変更後に、本体の AI Sudo でゲスト内の固定コマンドを実行した。実際の画面制御権や利用者の同意は検証していない。
