# TASKSCOPE

Lightweight, high-functionality Rust Task Manager for Windows featuring switchable **Swiss Monochrome (`NOIR` / `PAPER`)** and **Calm Windows 11 (`WIN11 DARK` / `WIN11 LIGHT`)** themes.

## Features

| Tab | Capabilities |
|---|---|
| **`PROCESSES`** | Virtualized 60fps table (`FLAT` / `TREE` / `GROUP`), sort by CPU/MEM/DISK/PID, live per-process sparklines, Priority Class control, **Suspend / Resume**, 2-step safe End Task & Kill Tree, Pin, Open Folder |
| **`PERFORMANCE`** | 4 interactive visualizers (`01 OVERVIEW` 4-ch oscilloscope with hover scrubber, `02 CORES` per-core matrix, `03 MEMORY` clickable top-consumers map, `04 GPU / IO` live NVIDIA GPU/VRAM/temp + storage) + SVG & JSON export |
| **`NETWORK`** | Live TCP/UDP socket table (click to jump to owning process) + per-adapter RX/TX throughput |
| **`STARTUP`** | Windows Startup entries (`HKCU Run`, `HKLM Run`, Startup folder) with instant filter & copy |
| **`ALERTS`** | Resource Guard spike monitor (configurable CPU/RAM thresholds) & process action log |

## Themes & Controls

- **Top Bar Quick Switch**: Cycle `NOIR` → `PAPER` → `W11 DARK` → `W11 LIGHT`, refresh rate (`0.5S` / `1S` / `2S` / `5S` / `PAUSE`), and open `SETTINGS` (`Ctrl+,`).
- **Fonts**: Embedded `IBM Plex Mono`, `Space Mono`, `JetBrains Mono`, `Space Grotesk`, plus Windows `Segoe UI` (`SEGOE / FLUENT`) and modern Japanese fallback.
- **Persistence**: Settings and pinned processes auto-save to `%APPDATA%\taskscope\state.json`.

## Run

```powershell
.\target\release\taskscope.exe
```
