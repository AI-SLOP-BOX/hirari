# Windows 11 QEMU/KVM VM（Linux ビルダー常駐）& `amec` 検証ガイド

Linux リモートビルダー（`aislopbox@192.168.0.21` / Fedora 45 / i7-13620H 16コア / RAM 15Gi / NVMe 空き 399GB）上に構築した Windows 11 VM を、**Kagari / Hirari などの AI-SLOP-Family 各アプリで共通利用**して Windows 実環境の UI・フォント・DPI・IME・`amec` スナップショットを検証するための手順書です。

> [!NOTE]
> Mac ローカルの SSD を消費しないよう、ISO・VM ディスク・Cargo `target/` はすべて `192.168.0.21` 側に置いています。

## 1. 構成ファイル（`192.168.0.21:~/vms/`）

| パス | 内容 |
| --- | --- |
| `~/vms/start-win11.sh` | KVM / 6 vCPU / 6GB RAM / Secure Boot / TPM 2.0 / VNC (`127.0.0.1:5900`) / RDP 転送 (`127.0.0.1:3389`) の起動スクリプト |
| `~/vms/win11.qcow2` | 60GB 可変サイズディスク（VirtIO） |
| `~/vms/win11.iso` | Windows 11 日本語 x64 公式 ISO（`Windows11_Client_x64_ja-jp_26300_9457.iso`, 8.4GB） |
| `~/vms/virtio-win.iso` | VirtIO ドライバ ISO（`virtio-win-0.1.302-1.iso`, 837MB） |
| `~/vms/OVMF_VARS.secboot.fd` | Secure Boot 対応 UEFI NVRAM |
| `~/vms/tpm/` | `swtpm` TPM 2.0 状態ディレクトリ |
| `~/vms/qemu.log` | QEMU 起動ログ |

## 2. VM の起動・停止・画面接続

```bash
# 起動（バックグラウンド）
ssh aislopbox@192.168.0.21 'nohup ~/vms/start-win11.sh > ~/vms/qemu.log 2>&1 < /dev/null &'

# 稼働確認
ssh aislopbox@192.168.0.21 'ps -ef | grep -E "qemu-system-x86_64|swtpm" | grep -v grep; ss -tlnp | grep 5900'

# Mac から SSH トンネル経由で VNC 接続（別ターミナルで開いたままにする）
ssh -N -L 5900:127.0.0.1:5900 aislopbox@192.168.0.21
open vnc://127.0.0.1:5900

# 停止（Windows 内のシャットダウン推奨）
ssh aislopbox@192.168.0.21 'pkill -TERM qemu-system-x86_64 || true'
```

## 3. Windows 11 初回インストール時のポイント

- 起動直後の「Press any key to boot from CD or DVD...」で何かキーを押す。
- インストール先ディスク一覧が空の場合: **「ドライバーの読み込み」→ `virtio-win.iso` 内の `viostor\w11\amd64`** を選択すると 60GB ディスクが表示されます。
- ネットワークアダプタが見えない場合: **`NetKVM\w11\amd64`** を読み込みます。
- インストール完了後は `start-win11.sh` を引数なしで起動するか、`win11.iso` のマウントを外してディスク起動にしてください（容量節約のため不要になれば `win11.iso` は削除可）。
- 便利設定: Windows 側で OpenSSH Server / リモートデスクトップ（RDP）を有効化しておくと、ホスト側 `127.0.0.1:3389` から接続できます。

## 4. Kagari / Hirari での `amec` 検証の使い方

VM 内で `amec.exe`（Windows ビルド）を用意すると、Linux 側と同じコマンド体系で Windows フォント（Segoe UI / Yu Gothic 等）や高DPI（`1.25` / `1.5` / `2.0`）のスナップショットを撮影できます。

```powershell
# 例: Kagari Studio
.\amec.exe check .\src\ui\ame\kagari_studio.ame
.\amec.exe measure .\src\ui\ame\kagari_studio.ame --width 1360 --height 840 --scale 1.25 --snapshot .\win_home_125.png
.\amec.exe measure .\src\ui\ame\kagari_studio.ame --width 1360 --height 840 --scale 2.0  --snapshot .\win_home_200.png

# 例: Hirari
.\amec.exe check .\<hirari-entry>.ame
.\amec.exe measure .\<hirari-entry>.ame --width 1360 --height 840 --scale 1.25 --snapshot .\hirari_win_125.png
```

### 確認ポイント（Mac / Linux との差分が出やすい箇所）
1. **フォントフォールバック・文字幅**: 日本語キャプションの折り返し・孤立改行・クリップ（`clipped_text_pixels: 0`）。
2. **DPI スケール**: Windows 標準の `125%` / `150%` でアイコンや1px罫線が滲まないか。
3. **ショートカット表記**: `Ctrl+K` / `⌘K` が OS に合わせて出ているか。
4. **IME / テキスト入力**: キャレット位置・色・変換確定後の表示。
5. **ウィンドウクローム / リサイズ**: 最小幅（`640×480` 等）付近でのレイアウト崩れ。

## 5. リソース運用メモ（Hirari 共有時の注意）

- `192.168.0.21` の RAM は **15Gi**、VM 割り当ては **6GB** です。
- **VM 起動中に並列 `cargo build` / `cargo test` を大量に走らせない**でください（スワップが増えやすくなります）。
- Rust ビルド時は引き続き `CARGO_INCREMENTAL=0` を付けて SSD を節約します。
- GPU パススルーなし構成のため、実 GPU ドライバ固有の描画（`wgpu` シェーダ等）は別途実機または手動トリガー CI で確認してください。
