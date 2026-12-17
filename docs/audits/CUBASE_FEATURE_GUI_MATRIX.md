# Cubase機能/GUIマトリクス監査（第540弾）

基準コミット: `d325038a`（第539弾）+ 本監査で実装する第540弾。
判定は Hirari のコード・UI表面・Linux検証証跡だけに基づく。Cubase実機との
同一工程比較はこの環境では実施していないため、本表は同等性・優位性を
主張しない。

## 判定語

- **画面完結（Linux検証）**: UI操作経路があり、Linuxスライスの自動テストで
  対象機能が通過した。実オーディオデバイスや第三者製品での検証を意味しない。
- **実装あり・部分**: 機能はあるが、宣言済みの制限や未対応分岐が残る。
- **エンジン契約のみ**: API/内部契約はあるが、画面からの制作工程が未確認。
- **未実装**: 利用者向け機能がない。
- **外部検証待ち**: このLinux環境に実体がないため検証できない。

## マトリクス

| 領域 | Hirari の現行証跡 | 判定 | 残件・注意 |
| --- | --- | --- | --- |
| プロジェクト保存/読込/アーカイブ/復旧 | 非同期save/archive/import worker、世代バックアップ、`.hirari-package`、versions/history画面。第563弾で故障注入（切り捨て/破損ロードのロールバック、原子保存の失敗時不変・孤児なし）を固定 | 画面完結（Linux検証） | 電源断耐性と実ファイルでの移行確認は未実施 |
| Arrange/トラック/クリップ/マーカー/コードレーン | AmeUI arrange、clip inspector、markers card、chord lane、comp lane attach | 画面完結（Linux検証） | 大規模セッションの体感・長時間安定性は別ゲート |
| トランスポート/テンポ/拍子/調号 | transport、tempo card（TAP TEMPO含む）、tempo/meter/key timeline、undo記録 | 画面完結（Linux検証） | 実機同期機器との位相検証は未実施 |
| 録音/テイク/コンピング/入力監視 | 録音、punch/cycle、take lane、comp quick-swipe、入力監視3状態、recovery card | 実装あり・部分 | 物理デバイス録音は外部検証待ち。環境内はPipeWire JACK duplexのignoredテスト通過まで |
| MIDI編集（ピアノロール） | note/velocity/continuous編集、quantize、humanize、groove、hitpoints、logical editor、drum mode（GMレーン名表示つき）。第813弾でMPEボイスルーティング（マスター/メンバーチャンネル、プレッシャー・タインブレ・ピッチベンド、RPN 0の感度、全ノートオフ）をプロジェクト単位のマネージャーに実装し、エンジンブロックのライブMIDIとプレビューMIDI経路へ結線した。第814弾でCore API（有効切替・ボイス数・倍率・声部JSON）とMIDIページのMPEカード（ON/OFF切替と発音中ボイス数表示）を追加した（Linuxのコア／UIテストで確認） | 画面完結（Linux検証） | ドラムレーン名は第602弾でプロジェクト保存されるカスタム上書きに対応し、第603弾で専用編集UI（ピアノロールのテキストフィールド）とundo記録を追加した。MPEはルーター、Core API、MIDIページのON/OFFカードまでで、ノートごとの表現をグラフィカルに編集する専用画面とRPNのセント分解能（CC 38）は残件（宣言付き） |
| Step Sequencer | 最大128ステップ、独立lane長、REVERSE、プリセット、スケール生成、拍子連動セパレータ、repeat再生 | 画面完結（Linux検証） | Cubase Pattern Editorとの画面・操作感の直接比較は未実施 |
| 譜面/Score編集 | 五線譜編集、声部、休符、タイ、beam分割、tuplets、調号/拍子の再掲、各種記譜マーク、drum/grace/cue等。第597弾で内容依存の横間隔（Gould式のsqrt重みによるノット間隔。表示のみでヒットテストと共有）を追加し、線形の等間隔配置から密度に応じた間隔へ移行した。第601弾で混合長tuplet（例: トリプレット四分＋八分）も検出して括弧と数字を付けるようにし、第605弾でgrace和音も共有ステムで本音runへビームされるようにした。第541弾でcross-staff beam（v1: 同一声部の単独ラインがスタッフ境界を跨ぐ場合のみ、両スタッフから間隙へ収束するステム）、第566弾でサイクル範囲端のリピート小節線、第567弾でボルタ括弧（1番/2番）、第568弾でMusicXML ending要素の出し入れ、第600弾で15ma/15mb（2オクターブ・オッターヴァ）の往復と譜面15ma/15mbラベル | 実装あり・部分 | 同時発音のある2ライン（両手）境界では結合しない宣言付き。ページ分割は用紙スロットを満たす拍数で改行するシステム積層方式（第569弾）で、第570弾でリハーサルマーク手前でのフレーズ改行（目標拍数の半分以上積んだ場合のみ、小節境界に一致するマークに限る）と最終システム以外の両端揃え（自然幅の0.8〜1.5倍の範囲でスロット幅へ寄せる）を追加し、第579弾で拍子・調号の変更位置も同じ改行規則の対象にした。第612弾で小節境界のみのDPによる全体最適化（目標拍数との二乗偏差＋フレーズ割引、最終システムは超過分のみ罰する）を追加した。ただし小節内の分割や音符間隔の微調整までは行わない |
| 楽譜出力 | PNG export、PDF export（現ウィンドウ）、PDF ALL（選択スパン32/64/128拍ごとの窓を連続ページ化し最大32ページ）、第544弾でPDF VEC（velloエンコーディングから復号した幾何パス）と第545弾でVEC ALL（ベクター全ページモード）、第550弾でテキスト帯をトレース輪郭パス化。用紙は第547弾で選択可能（A4横/A4縦/Letter横、36ptマージンでフィット、ヘッダーのサイクラーで切替）。Linuxでpopplerを開いて描画確認済み | 実装あり・部分 | ベクター化は幾何パス＋フォント輪郭（第653・657弾で譜面テキストを glyph run 化し、復号器が真のフォント輪郭として出力。ラスター帯トレースは本物の画像パッチ専用に残置）で、フォント組版PDFではない。第548弾で複数システムを1ページに積層し、第551弾でシステム定義を小節数ベースに移行（単一小節超過時は継続ウィンドウへ分割する第565弾込み、横2段・縦3段）、第552弾でシステムごとの自然幅（20px/拍一定）＋左寄せ、第569弾で改行を用紙充填式へ変更（スロット幅を満たす目標拍数まで小節を積む。A4横では約78拍目標＝4/4で20小節、A4縦では約55拍目標。最終システムだけ短く左寄せする組版慣行のまま）、第570弾でフレーズ改行と両端揃え（ラスター圧縮のため幅はスパン格子へスナップ）。用紙は3サイズ選択式（回転はしない）。第586弾で線形・放射グラデーションをPDFシェーディングとして復号できるようにし、第591弾でスイープグラデーションも楔形近似で復号できるようにし、第592弾でブラー矩形も多層角丸矩形の近似で復号できるようにし、第593弾で単色および線形・放射グラデーションブラシのグリフ実行ランもフォント輪郭として復号できるようにし（第594弾でグラデーション対応）、第595弾で画像ブラシのグリフ実行もクリップ＋画像XObjectで復号できるようにした（塗りのみ、Pad extendのみの宣言付き）（停止色のalphaは捨てる宣言付き） |
| 音声ピッチ/時間編集 | VariAudio segment編集、warp/flex、group quantize、ARA2 endpoint契約 | 画面完結（Linux検証） | 実ARA fixtureでharvest/archive往復を確認済み。商用ARAパートナー製品との連携は外部検証待ち |
| ミキサー/ルーティング/Control Room | mixer desk/dock、sends、VCA、direct routing、PDC、cue/control room、mix snapshots、track presets | 画面完結（Linux検証） | 実機モニター環境での信号比較は未実施 |
| プラグイン（VST3/CLAP） | AmeKitへ分離したprotocol/catalog、sandbox worker、multi-out、preset/blocklist、native editor attachのfixture検証 | 実装あり・部分 | 第三者VST3/AU/CLAPの網羅互換は外部検証待ち。`engine_capabilities_json()` の状態語は網羅検証済みを意味しない |
| オートメーション/MIDI Learn/マクロ | automation lanes、MIDI learn、macro mapping、plugin parameter automation | 画面完結（Linux検証） | 実コントローラでの長時間操作は未検証 |
| 外部同期/ビデオ | MIDI clock、SPP、MMC、MTC、video clip/sync | 実装あり・部分 | 同期先実機・タイムコード機器は外部検証待ち |
| 書き出し/納品 | bounce、stems、export queue、loudness preset/settle、score PNG/PDF。第564弾で単一書き出しのAIFF/AAC往復も固定（FLAC/MP3/キュー経路は既存） | 画面完結（Linux検証） | 納品先での再生確認は外部検証待ちの部分が残る |
| 交換形式 | MIDI、MusicXML（grace/調号/wedge/notations/harmony/ending/repeat/transpose等。第599弾で読み込み時にtransposeのchromaticシフトを鳴音ピッチへ反映し、第604弾でharmonyの拡張音もdegree要素として書き出すようにした）、DAWproject、archive、Moufu snapshot公開 | 実装あり・部分 | Cubase等外部DAWでの実ファイル往復は未検証。Moufuは一方向スナップショット公開が中心 |
| 空間音響 | speaker arrangement契約、HRTF kernel結線点 | エンジン契約のみ | Dolby Atmos等の外部レンダラー連携は未実装/外部検証待ち |
| OS/実機バックエンド | Linux JACK/ALSA環境内プローブ、soakテスト | 外部検証待ち | Windows ASIO実機、物理デバイス録音再生、第三者プラグイン網羅は未実施 |
| 配布/アクセシビリティ/長期運用 | diagnostics、recovery、history、署名・配布に向けた基盤作業。第559弾でPROJECT画面のアクセシビリティ監査（未ラベル44件→0件）を常設化し、第560弾で全画面（ARRANGE/MIXER/MIDI/AUDIO/PLUGINS/PROJECT）へ拡張して0件 | 実装あり・部分 | 第561弾でトラック／リージョンをシードしたデータ依存監査を追加（ARRANGEインスペクタの未ラベル2件を修正）。第562弾でネイティブコントロール表示＋トラックシードによりミキサーデスクも監査対象化し0件を確認。長時間・大規模セッションの実測は未完 |

## 第540弾で選んだ理由

譜面の画面表示、PNG出力、MusicXML/DAWproject交換までは揃っていたが、
印刷用PDFがなかった。PDFはこのLinux環境内で生成ファイルそのものを
検証できる（バイト列のxref/画像ストリーム検証、`pdfinfo`、`pdftoppm`
描画確認）ため、監査で特定した検証可能な空白の中で最も価値が高く、
リスクの小さい項目として選んだ。ベクター組版とページ分割は残件として
明示し、Cubase級と断言しない。
