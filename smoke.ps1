Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class Win32Probe {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string className, string windowName);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
}
"@

$exe = "target\release\cap-ime-switch.exe"
$logPath = "target\release\cap-ime-switch.log"

Get-Process cap-ime-switch -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800
# 清掉旧日志,便于断言本次运行的启动/退出标记
Remove-Item $logPath -ErrorAction SilentlyContinue

$a = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 1
$aliveA = -not $a.HasExited
# 托盘窗口现在是普通顶层窗口(不可见),用于接收 TaskbarCreated/关机/休眠消息
$h1 = [Win32Probe]::FindWindowW("CapIMESwitchTrayWindow", "CapIMESwitch")

$b = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 2

$aliveA2 = -not $a.HasExited
$aliveB = -not $b.HasExited
$msgBox = [Win32Probe]::FindWindowW("#32770", "CapIMESwitch")
$h2 = [Win32Probe]::FindWindowW("CapIMESwitchTrayWindow", "CapIMESwitch")

Write-Output "first_alive=$aliveA2 hidewin1=$h1 hidewin2=$h2"
Write-Output "second_alive=$aliveB prompt_shown=$($msgBox -ne [IntPtr]::Zero)"

# 提权模式(以管理员身份启动)涉及 UAC 弹窗,不在自动化冒烟范围内;
# 此处仅只读查询计划任务存在性,供人工核对提权功能状态
$taskExists = (schtasks.exe /Query /TN "CapIMESwitchElevated" 2>$null) -match "CapIMESwitchElevated"
Write-Output "elevated_task_exists=$taskExists"

# 通过 WM_CLOSE 让首个实例走正常退出路径,验证 [exit] clean 标记
if (-not $b.HasExited) { Stop-Process -Id $b.Id -Force }
$closed = $false
if ($aliveA2 -and $h1 -ne [IntPtr]::Zero) {
    [Win32Probe]::PostMessage($h1, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 800
    $closed = $a.HasExited
}
if (-not $closed -and $aliveA2) { Stop-Process -Id $a.Id -Force }

$logText = Get-Content $logPath -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
$logOk = ($logText -match "hook=0x") -and ($logText -match "\[exit\] clean")
Write-Output "closed_cleanly=$closed log_ok=$logOk log=$logPath"
if (-not $closed -or -not $logOk) {
    Write-Output "----- log tail -----"
    Get-Content $logPath -Tail 30 -Encoding UTF8 -ErrorAction SilentlyContinue
}
Write-Output "cleaned"
