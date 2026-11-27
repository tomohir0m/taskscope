# TASKSCOPE

Lightweight, high-functionality Rust Task Manager for Windows with **Japanese / English localization** and switchable **Swiss Monochrome (`NOIR` / `PAPER`)** and **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)** themes.

## Dual Aesthetic Modes

- **Swiss Monochrome (`NOIR` / `PAPER`)**: Sharp `2px` architectural top-nav studio, subtle 26px dot-grid stage, crisp bordered DataGrid rows, high-contrast black/white inversion.
- **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)**: Left Fluent navigation sidebar (`184px`) with minimalist vector icons & vertical accent pill, crisp `4px` controls, `8px` Mica cards, neutral selection surfaces (zero blue-on-blue overlap), and warm-amber Task Manager heat cells.

## Features

| Tab | Highlights |
|---|---|
| **プロセス (`PROCESSES`)** | Bordered DataGrid (`フラット / ツリー / グループ`), right-aligned tabular numbers with warm-amber CPU/RAM heat shading, right-click menu, **RAM Working Set Trim (`メモリ整理`)**, **Child Processes & Active Sockets in Inspector**, Priority & CPU Core Affinity editor, Suspend/Resume, safe 2-step End Task & Kill Tree |
| **パフォーマンス (`PERFORMANCE`)** | `01 概要` (4-ch oscilloscope + hover scrubber), `02 コア` (live sparklines per logical core), `03 メモリ` (stacked RAM/Swap + clickable top consumers), `04 GPU / I/O` (NVIDIA GPU/VRAM/temp + Disk/Net dual graphs + storage volumes) + SVG/JSON export |
| **ネットワーク (`NETWORK`)** | Bordered TCP/UDP socket DataGrid (`すべて / 待機中 / 接続済`), click to jump to owning process, right-click copy endpoint, adapter RX/TX totals |
| **スタートアップ (`STARTUP`)** | Bordered Windows Startup DataGrid (`HKCU/HKLM Run` & Startup folder) with instant filter, Copy command & Open folder |
| **アラート (`ALERTS`)** | Resource Guard spike monitor (configurable CPU/RAM thresholds) & process action history |

### Additional Utilities
- **Run New Task (`Ctrl+N`)**: Quick launcher modal with presets (`powershell`, `cmd`, `notepad`, `explorer`).
- **Live Localization**: Switch seamlessly between **日本語** (default) and **English** from the top bar or Settings (`Ctrl+,`).

## Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+F` | Focus process search |
| `Ctrl+N` | Open Run New Task modal |
| `↑` / `↓` | Navigate process list |
| `Del` | Trigger safe 2-step End Task |
| `Space` | Pause / resume sampling |
| `F5` | Force immediate refresh |
| `Ctrl+,` | Open / close Settings modal |

## Run

```powershell
.\target\release\taskscope.exe
```
