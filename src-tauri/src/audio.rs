//! 默认输出设备此刻有没有声音（WASAPI 峰值表）。
//!
//! 只看峰值，不采集音频、不碰麦克风、不记任何内容：
//! 有声音在放就当作「人在」，避免看视频/听课时被 5 分钟空闲停打断。
//! 取不到设备或 COM 失败一律当作没有声音，退回键鼠判断。

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// 峰值高于这个值才算出声音；留一点底噪余量，静音时不会误判。
const PEAK_THRESHOLD: f32 = 0.0005;

pub fn output_active() -> bool {
    peak().is_ok_and(|peak| peak > PEAK_THRESHOLD)
}

fn peak() -> windows::core::Result<f32> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            hr.ok()?;
        }
        let initialized = hr.is_ok();
        let result = read_peak();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

unsafe fn read_peak() -> windows::core::Result<f32> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }?;
    let meter: IAudioMeterInformation = unsafe { device.Activate(CLSCTX_ALL, None) }?;
    unsafe { meter.GetPeakValue() }
}
