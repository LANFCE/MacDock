# Read-only MacDock process sampling. No admin, app launch, desktop or config access.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$ProcessId,
    [Parameter(Mandatory)][string]$ImagePath,
    [Parameter(Mandatory)][string]$OutputFile,
    [ValidateRange(2, 8640)][int]$Samples = 12,
    [ValidateRange(1, 60)][int]$IntervalSeconds = 5,
    [ValidateSet('ambient', 'idle', 'active')][string]$Scenario = 'ambient',
    [switch]$SkipGpu
)
$ErrorActionPreference = 'Stop'
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputFile)
if (Test-Path -LiteralPath $destination) { throw 'Choose a new output file.' }
$expected = (Get-Item -LiteralPath $ImagePath).FullName
$process = Get-Process -Id $ProcessId
if ($process.ProcessName -ne 'macdock' -or $process.Path -ne $expected) {
    throw 'Wrong process or binary path.'
}
$started = $process.StartTime.ToUniversalTime()
$digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $expected).Hash
$logical = [Environment]::ProcessorCount
$os = Get-CimInstance Win32_OperatingSystem -Property Caption,Version,TotalVisibleMemorySize -ErrorAction SilentlyContinue
$cpu = Get-CimInstance Win32_Processor -Property Name -ErrorAction SilentlyContinue
$video = Get-CimInstance Win32_VideoController -Property Name,DriverVersion,CurrentRefreshRate -ErrorAction SilentlyContinue |
    Select-Object Name,DriverVersion,CurrentRefreshRate

function Get-MacDockIo {
    try {
        Get-CimInstance Win32_Process -Filter "ProcessId=$ProcessId" -Property ReadTransferCount,WriteTransferCount |
            Select-Object ReadTransferCount,WriteTransferCount
    } catch { return $null }
}

$clock = [Diagnostics.Stopwatch]::new()
$rows = [Collections.Generic.List[object]]::new()
function Add-MacDockObservation($counterSet) {
    $process.Refresh()
    if ($process.HasExited -or $process.StartTime.ToUniversalTime() -ne $started) {
        throw 'Process changed during sampling.'
    }
    $elapsed = $clock.Elapsed.TotalSeconds
    $cpuSeconds = $process.TotalProcessorTime.TotalSeconds
    $cpuPercent = $null
    if ($rows.Count) {
        $previous = $rows[$rows.Count - 1]
        $cpuPercent = 100 * ($cpuSeconds - $previous.cpuSeconds) / ($logical * ($elapsed - $previous.seconds))
    }
    $valid = @($counterSet.CounterSamples | Where-Object { $_ -and $_.Status -in 0,1 })
    $engine = @($valid | Where-Object Path -like '*\utilization percentage')
    $dedicated = @($valid | Where-Object Path -like '*\dedicated usage')
    $shared = @($valid | Where-Object Path -like '*\shared usage')
    $rows.Add([pscustomobject]@{
        seconds = $elapsed
        cpuSeconds = $cpuSeconds
        cpuPercent = $cpuPercent
        workingSetBytes = $process.WorkingSet64
        privateBytes = $process.PrivateMemorySize64
        handles = $process.HandleCount
        threads = $process.Threads.Count
        maxEnginePercent = $(if ($engine.Count) { ($engine | Measure-Object CookedValue -Maximum).Maximum } else { $null })
        dedicatedBytes = $(if ($dedicated.Count) { ($dedicated | Measure-Object CookedValue -Sum).Sum } else { $null })
        sharedBytes = $(if ($shared.Count) { ($shared | Measure-Object CookedValue -Sum).Sum } else { $null })
    })
}

$paths = @(
    "\GPU Engine(pid_$($ProcessId)_*)\Utilization Percentage",
    "\GPU Process Memory(pid_$($ProcessId)_*)\Dedicated Usage",
    "\GPU Process Memory(pid_$($ProcessId)_*)\Shared Usage"
)
$ioStart = Get-MacDockIo
$utcStart = [DateTime]::UtcNow
$clock.Start()
Add-MacDockObservation $null
if (!$SkipGpu -and (Get-Command Get-Counter -ErrorAction SilentlyContinue)) {
    # Localized or absent counters may yield only a subset, or no observations.
    Get-Counter -Counter $paths -SampleInterval $IntervalSeconds -MaxSamples $Samples -ErrorAction SilentlyContinue |
        ForEach-Object { Add-MacDockObservation $_ }
}
while ($rows.Count -le $Samples) {
    Start-Sleep -Seconds $IntervalSeconds
    Add-MacDockObservation $null
}
$clock.Stop()
$ioEnd = Get-MacDockIo
if ($process.HasExited) { throw 'Process exited before final I/O reading.' }
$last = $rows[$rows.Count - 1]
$report = [ordered]@{
    schema = 1
    scenario = $Scenario
    startUtc = $utcStart.ToString('o')
    processId = $ProcessId
    processStartUtc = $started.ToString('o')
    imageFileSha256 = $digest
    os = $os.Caption
    version = $os.Version
    visibleRamKiB = $os.TotalVisibleMemorySize
    cpu = @($cpu.Name)
    logicalProcessors = $logical
    video = @($video)
    requestedIntervalSeconds = $IntervalSeconds
    gpuRequested = !$SkipGpu
    elapsedSeconds = $last.seconds - $rows[0].seconds
    averageCpuPercent = 100 * ($last.cpuSeconds - $rows[0].cpuSeconds) / ($logical * ($last.seconds - $rows[0].seconds))
    ioReadBytes = $(if ($ioStart -and $ioEnd) { $ioEnd.ReadTransferCount - $ioStart.ReadTransferCount } else { $null })
    ioWriteBytes = $(if ($ioStart -and $ioEnd) { $ioEnd.WriteTransferCount - $ioStart.WriteTransferCount } else { $null })
    observations = $rows
}
$json = $report | ConvertTo-Json -Depth 5
$writer = [IO.StreamWriter]::new([IO.File]::Open($destination, [IO.FileMode]::CreateNew))
try { $writer.WriteLine($json) } finally { $writer.Dispose() }
[pscustomobject]$report | Select-Object elapsedSeconds,averageCpuPercent
