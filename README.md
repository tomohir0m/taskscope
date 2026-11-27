# TASKSCOPE

Lightweight, high-functionality Rust Task Manager for Windows with **Japanese / English localization** and switchable **Swiss Monochrome (`NOIR` / `PAPER`)** and **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)** themes.

## Dual Aesthetic Modes

- **Swiss Monochrome (`NOIR` / `PAPER`)**: Sharp `2px` architectural top-nav studio, subtle 26px dot-grid stage, crisp bordered DataGrid rows, high-contrast black/white inversion.
- **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)**: Left Fluent navigation sidebar (`188px`) with minimalist vector icons & vertical accent pill, crisp `4px` controls, `8px` Mica cards, neutral selection surfaces, and warm-amber Task Manager heat cells.

## Features

| Tab / Tool | Highlights |
|---|---|
| **プロセス (`PROCESSES`)** | Bordered DataGrid (`一覧 / ツリー / グループ`) with continuous vector tree guides, expand/collapse chevrons, count pills, warm-amber CPU/RAM heat shading, **RAM Trim (`メモリ整理`)**, **Child Processes & Active Sockets**, Priority & CPU Core Affinity editor, Suspend/Resume, safe 2-step End Task & Kill Tree |
| **パフォーマンス (`PERFORMANCE`)** | `01 概要` (4-ch oscilloscope + hover scrubber), `02 コア` (live sparklines per logical core), `03 メモリ` (stacked RAM/Swap + clickable top consumers), `04 GPU / I/O` (NVIDIA GPU/VRAM/temp + Disk/Net dual graphs + storage volumes) + SVG/JSON export |
| **ネットワーク (`NETWORK`)** | Bordered TCP/UDP socket DataGrid (`すべて / 待機中 / 接続中`), click to jump to owning process, right-click copy endpoint, adapter RX/TX totals |
| **スタートアップ (`STARTUP`)** | Bordered DataGrid with **Windows 11 `StartupApproved` Enable/Disable toggle**, `すべて / 有効 / 無効` filter, localized Japanese sources, Copy command & Open file location |
| **アラート (`ALERTS`)** | Resource Guard spike monitor (configurable CPU/RAM thresholds) & process action history |
| **ファイルロック犯人検索 (`Ctrl+L`)** | Native Windows Restart Manager API (`rstrtmgr.dll`) to detect which process locks any file or folder (also supports **Drag & Drop** onto the window) with 1-click View / Open Location / End Task |
| **ウィンドウ特定 (`Ctrl+Shift+W`)** | Countdown (`3s` / `5s` / immediate) → click any window on screen (even if minimized) to reveal its source `.exe` file, window title, PID, and 1-click Open Location |
| **新規タスク実行 (`Ctrl+N`)** | Quick command/app launcher modal with presets (`powershell`, `cmd`, `notepad`, `explorer`) |

## Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+F` | Focus process search |
| `Ctrl+N` | Open Run New Task modal |
| `Ctrl+L` | Open File Lock Finder modal |
| `Ctrl+Shift+W` | Start Window Picker (countdown + click capture) |
| `↑` / `↓` | Navigate process list |
| `Del` | Trigger safe 2-step End Task |
| `Space` | Pause / resume sampling |
| `F5` | Force immediate refresh |
| `Ctrl+,` | Open / close Settings modal |

## Run

```powershell
.\target\release\taskscope.exe
```
