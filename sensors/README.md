# Smooth U Sensors

可选的 Windows x64 本机温度服务。使用 [LibreHardwareMonitorLib 0.9.6](https://www.nuget.org/packages/LibreHardwareMonitorLib/0.9.6)，无需打开监控软件。Smooth U 的任务栏、双盘温度和逍遥 OS 都可独立使用。

## 使用

1. 电脑需要有 x64 .NET 10 运行时和已安装的 [PawnIO](https://pawnio.eu/)。组件不安装驱动，不改变驱动启动类型。如已安装的 PawnIO 为手动启动且已停止，服务会在收到订阅时启动它，不会停止其他软件共用的驱动。
2. 核对构建来源，在发布目录用管理员 PowerShell 执行 `.\SmoothUSensors.exe --install`。这一步单独执行，任务栏安装程序不会安装服务。三次采样至少两次读到有效 CPU 温度才会注册服务。安装后再次检查本机管道和连续三次读数，校验失败会尝试回滚。已有同名服务或安装目录时拒绝覆盖。
3. 在 Smooth U 打开 **设置 → 任务栏组件 → 硬件温度 → 图标内**。初次连接需等待传感器初始化。使用率在上，温度在下。内存取有实时读数的 DIMM 中的最高温，没有可用通道时，任务栏会在内存下排显示最忙物理硬盘的活动率，悬停可查看盘符。硬盘由任务栏直接读取。
4. 选「关闭」即可断开温度订阅。若要移除服务，在原发布目录用管理员 PowerShell 执行 `.\SmoothUSensors.exe --uninstall`。升级前先卸载旧服务，再执行新版本的安装命令。卸载服务会保留 PawnIO、任务栏和设置。

## 运行和排查

- 服务名为 `SmoothUSensors`，主程序位于 `%ProgramFiles%\Smooth U Sensors`。Windows 使用 LocalSystem 自动启动服务，任务栏保持普通权限。服务没有窗口、托盘、网络接口或读数日志。未连接时只等待本机客户端。
- 普通用户在发布目录运行 `.\SmoothUSensors.exe --status` 可以直接检查服务返回的三个样本。也可以运行 `.\SmoothUSensors.exe --self-test`，只校验读数筛选和编码，不访问硬件。`--check` 是直接调用硬件库的诊断模式，普通权限下可能读不到温度。
- 只启用 CPU 和内存，优先使用 CPU Package。内存仅使用 DIMM 上编号为 0 的实时温度，排除分辨率和各类阈值。服务并不保证所有设备都有独立的内存温度传感器。
- 本机交互用户可读管道 `\\.\pipe\SmoothU.Local.Temperatures.v1`。服务拒绝网络连接，不接收客户端命令。每帧 16 字节，依次为 `SUT1`、8 字节 Unix 秒、2 字节 CPU 和 2 字节内存温度，数值采用小端序，单位为 0.01°C，零代表缺失。
- 最多四个客户端共享采样，每路约两秒一帧。最后一个客户端断开后，服务在下次写入检测到断开时释放传感器。任务栏不会等待传感器初始化，超过十秒的读数会被丢弃。服务缺失或读数不完整时，任务栏会尝试从本机已打开的 HWiNFO 共享内存补足相应字段。

## 从源码构建

在仓库根目录用 Windows x64 和 .NET 10 SDK 执行下列命令。Rust 的常规构建和上游更新不依赖此项目。

```powershell
dotnet restore sensors --locked-mode
dotnet publish sensors -c Release --no-restore -o .\out\sensors
.\out\sensors\SmoothUSensors.exe --self-test
```

安装程序仅复制单文件发布的 `SmoothUSensors.exe`。组件通过 NuGet 引用未修改的库，依赖版本和哈希见 [packages.lock.json](packages.lock.json)。[LibreHardwareMonitor 源码](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/tree/3d331e3370efb858411f19511373eff65a218701) 和 [第三方声明](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/3d331e3370efb858411f19511373eff65a218701/THIRD-PARTY-NOTICES.txt) 可独立查阅。
