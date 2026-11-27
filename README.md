# TASKSCOPE

Lightweight, high-functionality Rust Task Manager for Windows featuring switchable **Swiss Monochrome (`NOIR` / `PAPER`)** and **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)** UI layouts & themes.

## Dual Aesthetic Modes

- **Swiss Monochrome (`NOIR` / `PAPER`)**: Sharp `2px` architectural top-nav studio, subtle 26px dot-grid stage, hairline catalog rows, high-contrast black/white inversion.
- **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)**: Left Fluent navigation sidebar (`184px`) with minimalist vector icons & vertical accent pill, soft Mica rounded cards (`8px`), calm muted blue accent, and `Segoe UI` typography.

## Features

| Tab | Capabilities |
|---|---|
| **`PROCESSES`** | 60fps virtualized table (`FLAT` / `TREE` / `GROUP`), right-aligned tabular numbers with subtle CPU/RAM heat shading, **right-click context menu**, keyboard nav (`Ctrl+F`, `↑`/`↓`, `Del`, `Space`), live per-process sparklines, Handles, `x64`/`x86` arch, Priority control, **interactive CPU Core Affinity editor**, **Suspend / Resume**, 2-step safe End Task & Kill Tree |
| **`PERFORMANCE`** | `01 OVERVIEW` (4-ch oscilloscope with Y-axis ticks & hover scrubber), `02 CORES` (**live sparkline inside every logical core**), `03 MEMORY` (stacked RAM/Swap + clickable top consumers), `04 GPU / IO` (NVIDIA GPU/VRAM/temp + dual-line Disk R/W & Net ↓/↑ oscilloscopes + storage volumes) + SVG/JSON export |
| **`NETWORK`** | Proportional clipped TCP/UDP socket table with `ALL / LISTEN / ESTAB` filter, click to jump to owning process, right-click copy endpoint, adapter RX/TX totals |
| **`STARTUP`** | Multi-column Windows Startup table (`HKCU/HKLM Run` & Startup folder) with instant filter, Copy command & Open folder |
| **`ALERTS`** | Resource Guard spike monitor (configurable CPU/RAM thresholds) & process action log |

## Shortcuts

- `Ctrl+F`: Focus process search
- `↑` / `↓`: Navigate processes
- `Del`: Trigger safe 2-step End Task
- `Space`: Pause / resume sampling
- `F5`: Force immediate refresh
- `Ctrl+,`: Open / close Settings modal

## Run

```powershell
.\target\release\taskscope.exe
```
