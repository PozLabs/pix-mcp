# `pixtool.exe` — complete command reference (PIX on Windows 2612.15)

> **Source of truth: the installed binary, not a blog.** The command index matches
> `pixtool --help` from `C:\Program Files\Microsoft PIX\2612.15\pixtool.exe`. The sections for
> `launch`, `open-capture`, `save-event-list`, `save-resource`, `save-high-frequency-counters`,
> `recapture-region`, `upgrade-gpu-capture`, and `take-new-timing-capture` were re-checked
> against 2612.15 (only `open-capture` and `take-new-timing-capture` changed); the remaining
> sections are verbatim dumps from 2603.25 (2026-06-12). `collect-occupancy` was removed in
> 2612.x. Regenerate after a PIX update — option sets change between versions.
>
> Reproduce:
> ```powershell
> $pt = (Get-ChildItem 'C:\Program Files\Microsoft PIX\*\pixtool.exe' | Sort-Object FullName | Select-Object -Last 1).FullName
> & $pt --help
> foreach ($c in @('launch','launch-app','set-gpu-capture-parameters','take-capture',
>   'programmatic-capture','save-capture','save-all-captures','open-capture','list-counters',
>   'save-event-list','run-debug-layer','save-high-frequency-counters',
>   'save-screenshot','save-resource','begin-recapture','end-recapture','recapture-single-playback',
>   'perform-single-playback','recapture-region','take-new-timing-capture','attach','export-to-cpp',
>   'upgrade-gpu-capture')) { "### $c"; & $pt --help $c }
> ```

## Invocation model

```
pixtool [--help [<command>]] [...] <command> [<command>] [...]
```

- **Multiple commands per line**, executed left-to-right in one process — this is how
  you chain `launch … take-capture save-capture …` or
  `open-capture … save-event-list …`.
- A **caret `^`** splits a long command line across multiple lines (cmd.exe).
- Exit code note: several read-only/help paths return a non-zero/`0xFFFFFFFF` exit code
  even on success — don't treat a non-zero exit as failure for `--help`/analysis verbs;
  parse stdout.

### Global options (before any command)

| Option | Meaning |
|--------|---------|
| `--help` | Show the top-level help message. |
| `--help <command>` | Show help for a specific command. |
| `--output=<level>` | Output verbosity: `quiet`, `trace` (default), `engine`, `verbose`. |
| `--log=<level>` | Log-file verbosity: same levels + `off`. Default `verbose`. |
| `--log-file=<filename>` | Log-file path. Default `pixtool.log` in `%TEMP%`. |

### Official example chains (from the binary)

```
pixtool launch d3d12hellotriangle.exe take-capture --open save-capture foo.wpix
pixtool open-capture foo.wpix save-event-list eventlist.txt --counters=*
pixtool open-capture foo.wpix list-counters
pixtool open-capture --remote=192.168.1.1 foo.wpix save-event-list eventlist.txt --counter-groups=D3D*
```

## Command index (23 verbs in 2612.15)

| # | Command | One-line |
|---|---------|----------|
| 1 | [`launch`](#launch) | Launch an executable for GPU capture |
| 2 | [`launch-app`](#launch-app) | Launch a UWP app for GPU capture |
| 3 | [`set-gpu-capture-parameters`](#set-gpu-capture-parameters) | Set parameters for all subsequent captures |
| 4 | [`take-capture`](#take-capture) | Take a GPU capture of the currently launched app |
| 5 | [`programmatic-capture`](#programmatic-capture) | Wait for an app-triggered programmatic capture |
| 6 | [`save-capture`](#save-capture) | Save the currently open capture to a file |
| 7 | [`save-all-captures`](#save-all-captures) | Save all recently taken captures to a directory |
| 8 | [`open-capture`](#open-capture) | Open a `.wpix` GPU capture for analysis |
| 9 | [`list-counters`](#list-counters) | List all available counters |
| 10 | [`save-event-list`](#save-event-list) | Save the event list as CSV |
| 11 | [`run-debug-layer`](#run-debug-layer) | Force a playback with the D3D12 debug layer |
| 12 | [`save-high-frequency-counters`](#save-high-frequency-counters) | Save High Frequency Counters CSV |
| 13 | [`save-screenshot`](#save-screenshot) | Save the capture's screenshot as PNG |
| 14 | [`save-resource`](#save-resource) | Save a resource from a given draw call |
| 15 | [`begin-recapture`](#begin-recapture) | Begin a capture of pixtool itself |
| 16 | [`end-recapture`](#end-recapture) | End a recapture |
| 17 | [`recapture-single-playback`](#recapture-single-playback) | Capture a playback of the open file |
| 18 | [`perform-single-playback`](#perform-single-playback) | Perform one playback of the open file |
| 19 | [`recapture-region`](#recapture-region) | Recapture a GlobalID region of the open file |
| 20 | [`take-new-timing-capture`](#take-new-timing-capture) | Take a Timing Capture |
| 21 | [`attach`](#attach) | Attach to a running process |
| 22 | [`export-to-cpp`](#export-to-cpp) | Export the captured frame as a C++ project |
| 23 | [`upgrade-gpu-capture`](#upgrade-gpu-capture) | Upgrade a capture file to the latest format |

> **Removed in 2612.x:** `collect-occupancy` (present in 2603.25) is no longer listed.
> `pix_status` reports `occupancy_collection: false` on these versions.

> **Not in pixtool:** *Pixel History* and *Debug Pixel* are **GUI-only** (WinPix.exe) —
> they are not pixtool verbs. The closest headless equivalents are
> [`save-resource --global-id`](#save-resource) (dump the RTV/depth bound at a specific
> event) and [`save-event-list`](#save-event-list) (per-event counters).

---

## Capture (launch / acquire)

### <a id="launch"></a>1. `launch`
```
launch <exe> [...]
Launches an executable for GPU capture

    --command-line=<cl>                 Sets the command line parameters to pass to the executable.
    --working-directory=<dir>           Sets the working directory
                                        Default: the directory containing the exe
    --setenv=<envVar>                   Sets the environment variables of the executable.
                                        envVar format: <VARNAME=VARVALUE>
                                        The first instance of "=" separates name and value.
                                        Specify multiple times for multiple variables, e.g.
                                        --setenv="VAR1=VALUE1" --setenv="VAR2=VALUE2"
    --remote=<machine name>             Specifies the remote capture machine. Default: localhost
    --timing                            Launch the app for Timing Capture.
    --force11on12                       Forces PIX to use D3D11on12.
    --captureFromStart                  Forces PIX to start capturing before the app starts running.
```
> ⚠️ **2603.25 parsing caveat (verified):** `--command-line=<value>` is rejected when the
> value **contains a space** (`foobar` parses; `foo bar` → `Unknown option`) or starts
> with `-`/`+`. Multi-token game args (`-windowed +runworld worlds\...\c01`) cannot be
> passed this way — drive the world via `autoexec.cfg` instead, or `--setenv`.

### <a id="launch-app"></a>2. `launch-app`
```
launch-app <package> <application> [...]
Launches a UWP app for GPU capture

    <package>          The Package Full Name of the package containing the app.
    <application>      The Application ID of the app.
    --remote=<machine name>   Specifies the remote capture machine. Default: localhost
    --timing           Launch the app for Timing Capture.
    --force11on12      Forces PIX to use D3D11on12. Mutually exclusive with --ignoreD3D11.
    --ignoreD3D11      Forces PIX to ignore D3D11 API calls. Mutually exclusive with --force11on12.

Use the PIX UI to determine values to pass to this command. Under PC Connection /
Select Target Process / Launch UWP, right-click on an app and choose 'Copy pixtool
Launch Command' to copy the command to the clipboard.
```

### <a id="set-gpu-capture-parameters"></a>3. `set-gpu-capture-parameters`
```
set-gpu-capture-parameters [--frames=<n>] [...]
Sets the parameters for all subsequent captures

    --frames=<n>            Number of frames to capture. Default: 1
    --capture-key=<F1-F12>  Sets the manual capture key (F1-F12 only). Default: F11
    --winml                 Uses Windows ML Work as the frame delimiter instead of Present-to-Present.
    --remote=<machine name> Remote capture machine to configure. Default: localhost
```

### <a id="take-capture"></a>4. `take-capture`
```
take-capture [--open] [...]
Take a GPU capture of the currently launched app

    --open          Opens this capture on the target machine after taking it.
    --winml         Uses Windows ML Work as the frame delimiter instead of Present-to-Present.
    --frames=<n>    Number of frames to capture. Default: 1, or as set by set-gpu-capture-parameters.
```
> Takes the **next presented frame(s)** after the verb runs — for a `launch … take-capture`
> chain that is the first rendered frame (e.g. a title/loading screen), **not** a specific
> gameplay frame. For a targeted frame use [`programmatic-capture`](#programmatic-capture)
> with the app's own PIX trigger.

### <a id="programmatic-capture"></a>5. `programmatic-capture`
```
programmatic-capture [--open] [--until-exit]
Wait for a programmatic capture to be triggered by the currently launched app

    --open         Opens the programmatic capture on the target machine after it is triggered.
    --until-exit   Captures all programmatic captures from the app into multiple capture files.
                   Use save-all-captures to save these files to a specific directory.
```
> Pairs with the application's in-process PIX trigger (`PIXBeginCapture`/`PIXEndCapture`) so
> the captured frame is the exact one the application asks for.

### <a id="save-capture"></a>6. `save-capture`
```
save-capture <filename>
Saves the currently open capture to the given filename
```

### <a id="save-all-captures"></a>7. `save-all-captures`
```
save-all-captures <directory>
Saves all recently taken captures to the specified directory
(those taken with take-capture or programmatic-capture)

Example:
  pixtool launch d3d12hellotriangle.exe take-capture take-capture save-all-captures c:\output
  pixtool launch d3d12hellotriangle.exe programmatic-capture --until-exit save-all-captures c:\output
```

### <a id="attach"></a>21. `attach`
```
attach <targetProcessId>
Attach to the specified running process

    <targetProcessId>          Target Process Id.
    --remote=<machine name>    Specifies the remote capture machine. Default: localhost
```
> ⚠️ **GPU capture requires launch-under-PIX.** Attaching to a process that was started
> normally and then running `take-capture` fails with
> `PIXTOOL17 — Process not launched for GPU Capture`. `attach` is usable for processes
> PIX itself launched.

---

## Analysis (open + extract) — requires Windows **Developer Mode**

> `save-event-list`, `save-resource`, `save-screenshot` and other playback verbs fail with
> `E_PIX_FEATURE_REQUIRES_DEVELOPER_MODE` unless Developer Mode is enabled
> (Settings → Developer Mode, or admin:
> `reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock /v
> AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1`). Capture does **not** need it.

### <a id="open-capture"></a>8. `open-capture`
```
open-capture <filename> [...]
Opens a Windows GPU capture wpix file

    --remote=<machine name>                       Specifies the remote analysis machine.
                                                  Default: localhost
    --use-replay-time-executeindirect-buffers     Use replay-time ExecuteIndirect argument buffers instead of capture-time
                                                  buffers for any commands operating on this capture.
    --disable-gpu-plugins                         Do not load GPU Plugins while the capture is open.
    --enable-recreate-at-gpuva                    Recreate heaps and buffer resources at at capture-time GPUVAs if the replay device supports it

    --disable-application-specific-driver-state   Do not set application specific driver workarounds during replay
    --force-set-application-specific-driver-state Force set application specific driver workarounds during replay, irrespective of device/driver mismatch
```
> **Changed in 2612.x:** `--enable-application-specific-driver-state` (2603.25) was replaced by
> `--disable-application-specific-driver-state`; the workarounds are now applied by default.

### <a id="list-counters"></a>9. `list-counters`
```
list-counters
Lists all the available counters
```

### <a id="save-event-list"></a>10. `save-event-list`
```
save-event-list <filename> [...]
Saves the event list in CSV format

    --counters=<pattern>        Includes counters matching the pattern. Queue ID, Name and
                                Global ID are always included. Repeatable. '*' matches any
                                sequence of characters.
    --counter-groups=<pattern>  Includes all counters inside matching counter groups.
                                e.g. "D3D:*" includes all the D3D counters.
    --queue-name=<queue name>   The name of the queue to use for the event list.
```
> The per-draw table (with the always-present **Global ID** column) is how you find the
> Global ID of a draw to feed [`save-resource --global-id`](#save-resource).

### <a id="run-debug-layer"></a>11. `run-debug-layer`
```
run-debug-layer
Forces a playback with the debug layer enabled
This command doesn't generate any output, although it does validate that playback succeeds.
```

### <a id="save-high-frequency-counters"></a>12. `save-high-frequency-counters`
```
save-high-frequency-counters <filename> [...]
Collects and saves High Frequency Counters data in CSV format

    --counters=<pattern>   Includes counters matching the pattern. Repeatable. '*' wildcards.
    --merge                Merges the timestamps to a single column and coalesces the counter data.
```

### <a id="save-screenshot"></a>13. `save-screenshot`
```
save-screenshot <filename>
Saves the capture's screenshot as a PNG file
```

### <a id="save-resource"></a>14. `save-resource`
```
save-resource <filename> [...]
Saves a resource from a given draw call

Resource Selection:
    --rtv=<RenderTargetView index>  Which RTV (in an API call with multiple RTVs) to save. Default: 0
    --depth                         Save a visual representation of a depth buffer. PNG only.

Event Selection:
    --global-id=<Global ID>         Save the resource from the event with this Global ID.
    --marker=<name>                 Save resource from the last child with a bound instance,
                                    under the named PIX marker.

Defaults: RTV 0; the current contents of the resource in the LAST event that has it bound.
Use --global-id or --marker to choose the event. File format is set by the extension.
When a marker appears in multiple queues, the behavior is undefined.
```
> `--global-id=<id>` dumps the bound render target (or `--depth`) as it stood at that
> specific draw — the closest headless analogue of GUI Pixel History.

---

## Recapture / replay / region

### <a id="begin-recapture"></a>15. `begin-recapture`
```
begin-recapture
Begins a capture of pixtool itself
pixtool must be launched for GPU capture from either PIX or another instance of pixtool;
otherwise this command will fail.
```

### <a id="end-recapture"></a>16. `end-recapture`
```
end-recapture
Ends a recapture
begin-recapture must precede this command.
```

### <a id="recapture-single-playback"></a>17. `recapture-single-playback`
```
recapture-single-playback [...]
Performs capture of a playback of the currently open file

    --include-recreation   Captures the recreation events executed by replay, rather than excluding them.
    --expand-execute       Expands the contents of ExecuteIndirect argument buffers during replay.
```

### <a id="perform-single-playback"></a>18. `perform-single-playback`
```
perform-single-playback [...]
Performs one single playback of the currently open file

    --do-not-expand-executeindirect  Do not expand ExecuteIndirect argument buffers into the
                                     parent command list during replay.
    --loop                           Repeatedly performs the single playback until the process is terminated.
    --loop-count                     How many times to loop. Default 0 = loop indefinitely.
                                     Only valid with --loop.
    --time-cpu                       Measure the time taken to record the command list during playback.
                                     Writes a CSV in the CWD with per-API record times.
    --measure-cycles                 Measure CPU time in cycles instead of milliseconds.
                                     Only valid with --time-cpu.
```

### <a id="recapture-region"></a>19. `recapture-region`
```
recapture-region <outputFilePath> [...]
Recaptures a region of the currently open capture file

    --start   First GlobalID to include (inclusive)
    --end     Last GlobalID to include (inclusive)

Example:
  pixtool open-capture c:\mydir\foo.wpix recapture-region c:\mydir\recaptured_foo.wpix --start=4 --end=5
```

---

## Timing capture

### <a id="take-new-timing-capture"></a>20. `take-new-timing-capture`
```
take-new-timing-capture <filename> [--duration=<n>] [...]
Take a New Timing Capture of the current app and save it

    filename                                Target capture file path. The target path directory must exist.

    --duration=<n>                          Capture duration in milliseconds
                                            Default: 100

    --until-exit                            Capture until the target process exits.
                                            Cannot be combined with --duration.

    --circular                              Capture into a ring buffer that keeps the most recent data
                                            instead of capturing sequentially. Use --max-file-size-mb to
                                            control how much history the ring buffer retains.
                                            Cannot be combined with --etl.

    --max-file-size-mb=<n>                  Memory limit for the circular capture ring buffer, in
                                            megabytes. Has no effect without --circular.
                                            Default: 4096, Min: 256, Max: 8192

    --etl                                   Write the raw ETW trace to <filename> instead of processing
                                            it into a .wpix capture.

    --sample-rate=<n>                       CPU sampling rate in samples per second, no effect if --no-cpu-samples is specified
                                            Default: 1000, Min: 1, Max: 8000

    --no-cpu-samples                        Exclude CPU samples from the capture

    --no-callstacks                         Do not capture callstacks on context switches

    --no-gpu-timings                        Exclude GPU timings from the capture. This also excludes
                                            GPU memory usage.

    --no-gpu-memory                         Exclude GPU memory usage from the capture

    --no-gpu-only-events                    Also show PIX events raised on GPU contexts on the CPU
                                            timeline of the thread that raised them

    --file-io                               Capture file I/O events

    --virtual-alloc-events                  Capture VirtualAlloc/VirtualFree events

    --heap-alloc-events                     Capture heap allocation events

    --pix-alloc-events                      Capture PIX memory allocation events

    --page-faults                           Capture page fault events

    --clr-data                              Capture .NET/CLR data for managed applications

    --stacks-for-all-processes              Capture callstacks for every process, not just the target

    --merge-kernel-images                   Merge kernel images so that kernel symbols resolve

    --minimal-instrumentation               Use minimal ETW instrumentation of the D3D12 runtime. Includes
                                            GPU timings for PIX events, markers, and command list executions only.
                                            Requires Agility SDK 1.717 or newer.

The camelCase spellings that earlier releases accepted -- --sampleRate, --noCpuSamples,
--noCallstacks and --noGpuTimings -- still work, so existing scripts do not need updating.
```
> Timing captures require **administrator** privileges. pix-mcp keeps the camelCase spellings
> for compatibility with 2603.x and emits the 2612-only switches only when requested.

---

## Export / maintenance

### <a id="export-to-cpp"></a>22. `export-to-cpp`
```
export-to-cpp <directory> [--force] [--use-winpixeventruntime] [...]
Exports PIX captured frame as C++ project

    --force                                     Overwrites files with same name.
    --use-winpixeventruntime                    Acknowledge/accept the WinPixEventRuntime license.
                                                https://www.nuget.org/packages/WinPixEventRuntime
    --use-agilitySdk                            Acknowledge/accept the DirectX 12 Agility SDK license.
                                                https://www.nuget.org/packages/Microsoft.Direct3D.D3D12
    --use-replay-time-executeindirect-buffers   Replay ExecuteIndirects using replay-time argument
                                                buffers (default uses copies of capture-time buffers).

Example:
  pixtool open-capture d3d12hellotriangle.exe export-to-cpp --use-winpixeventruntime --use-agilitySdk C:\exportedprojects
  pixtool launch C:\...\D3D12HelloTriangle.exe take-capture --open export-to-cpp --force --use-replay-time-executeindirect-buffers C:\exportedprojects
```

### <a id="upgrade-gpu-capture"></a>23. `upgrade-gpu-capture`
```
upgrade-gpu-capture <sourceCapturePath> [--dest=<destCapturePath>]
Upgrades a GPU capture file to the latest format

    --dest=<destCapturePath>   Destination for the upgraded capture.
                               If omitted, sourceCapturePath is overwritten.
```

---

## Common verb chains

| Need | Verb chain | pix-mcp tool |
|------|-----------|--------------|
| Capture an application-selected frame | `launch <exe> programmatic-capture save-capture frame.wpix` | `pix_programmatic_capture` |
| Capture a later frame of a launched app | `launch <exe>` then `attach <app pid> take-capture save-capture frame.wpix` | `pix_launch` + `pix_gpu_capture` |
| List every event + Global IDs + GPU durations | `open-capture frame.wpix save-event-list events.csv --counters=*Duration*` | `pix_get_event_list` / `pix_analyze_frame` |
| Dump the render target a specific draw wrote | `open-capture frame.wpix save-resource draw.png --global-id=<id>` (add `--rtv=N` / `--depth`) | `pix_get_screenshot` |
| Isolate a pass into a smaller capture | `open-capture frame.wpix recapture-region pass.wpix --start=<id> --end=<id>` | `pix_recapture_region` |
| Hardware counter samples over time | `open-capture frame.wpix save-high-frequency-counters hfc.csv` | `pix_save_high_frequency_counters` |
| GUI Pixel History & Debug Pixel | open in WinPix.exe (GUI-only; not a pixtool verb) | `pix_open_capture` |
