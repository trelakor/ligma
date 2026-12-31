//! The models Ligma runs on this device with ONNX Runtime: BiRefNet for
//! Remove background (see background.rs), SAM 2.1 for Select object (see
//! objects.rs) and 4xNomosWebPhoto_RealPLKSR and two Real-ESRGAN models
//! for Upscale (see upscale.rs). Each is downloaded when it's first needed, once asked,
//! or from Settings, which can also remove it. Downloads are checked
//! against their SHA-256. ONNX Runtime is linked in on Windows. Macs with
//! Apple silicon download it along with the first model, as it needs
//! macOS 14

use serde::Serialize;
use tauri::{AppHandle, Manager, Webview};

/// A model as Settings shows it
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelState {
    /// This device can run it
    supported: bool,
    installed: bool,
    /// On disk once installed, otherwise to download
    bytes: u64,
    /// Percent downloaded, while it downloads
    downloading: Option<u8>,
}

/// Whether this device can run the models. ONNX Runtime needs macOS 14
pub fn supported() -> bool {
    cfg!(birefnet) && crate::background::available()
}

#[cfg(birefnet)]
pub use download::*;

/// The model Settings names: "background", "objects", "upscale",
/// "upscale-fast" or "upscale-art"
#[cfg(birefnet)]
fn named(name: &str) -> Option<&'static Model> {
    ALL.into_iter().find(|model| model.name == name)
}

/// Whether the model named `name` is there for an AI tool to use, or what
/// to tell it. Asks the person for it, without waiting for them, as AI
/// tools give up on slow calls
pub fn offer(app: &AppHandle, name: &str) -> Result<(), String> {
    #[cfg(birefnet)]
    if let Some(model) = named(name).filter(|_| supported()) {
        return model.offer(app);
    }
    let _ = (app, name);
    Ok(())
}

fn model_state(app: &AppHandle, name: &str) -> ModelState {
    #[cfg(birefnet)]
    if let Some(model) = named(name).filter(|_| supported()) {
        return model.state(app);
    }
    let _ = (app, name);
    ModelState::default()
}

/// Shows the model's state in the settings window, if open
#[cfg_attr(not(birefnet), allow(dead_code))]
fn show_state(app: &AppHandle, name: &str) {
    if let Some(window) = app.get_webview_window(crate::settings::WINDOW) {
        let state = serde_json::to_string(&model_state(app, name)).unwrap();
        let _ = window.eval(format!("window.applyModel?.({name:?}, {state})"));
    }
}

#[tauri::command]
pub async fn get_model(app: AppHandle, webview: Webview, name: String) -> Option<ModelState> {
    crate::settings::from_settings_window(&webview).then(|| model_state(&app, &name))
}

/// Downloads a model from Settings
#[tauri::command]
pub async fn install_model(app: AppHandle, webview: Webview, name: String) {
    if !crate::settings::from_settings_window(&webview) || !supported() {
        return;
    }
    #[cfg(birefnet)]
    if let Some(model) = named(&name) {
        model.install(&app);
    }
    let _ = (app, name);
}

/// Stops a model's download
#[tauri::command]
pub async fn cancel_model(webview: Webview, name: String) {
    if crate::settings::from_settings_window(&webview) {
        #[cfg(birefnet)]
        if let Some(model) = named(&name) {
            model.cancel();
        }
        let _ = name;
    }
}

/// Removes a model from Settings
#[tauri::command]
pub async fn uninstall_model(app: AppHandle, webview: Webview, name: String) {
    if !crate::settings::from_settings_window(&webview) {
        return;
    }
    #[cfg(birefnet)]
    if let Some(model) = named(&name) {
        model.uninstall(&app);
    }
    let _ = (app, name);
}

#[cfg(birefnet)]
mod download {
    use std::fs::File;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};

    use ort::environment::Environment;
    use sha2::{Digest, Sha256};
    use tauri::{AppHandle, Manager};

    use super::ModelState;

    /// A file a model needs, downloaded into the models folder as `file`,
    /// or as `entry` taken out of a .tgz. `size` and `sha256` are the
    /// download's
    pub struct Download {
        url: &'static str,
        sha256: &'static str,
        size: u64,
        pub file: &'static str,
        entry: Option<&'static str>,
    }

    /// Microsoft's build, which needs macOS 14
    #[cfg(target_os = "macos")]
    pub const RUNTIME: Download = Download {
        url: "https://github.com/microsoft/onnxruntime/releases/download/v1.31.1/onnxruntime-osx-arm64-1.31.1.tgz",
        sha256: "2e1344a1926ee50eb25b38153cb6992c3567515aef0e677a1a520a1798896d6f",
        size: 36_936_435,
        file: "libonnxruntime.dylib",
        entry: Some("onnxruntime-osx-arm64-1.31.1/lib/libonnxruntime.1.31.1.dylib"),
    };

    /// BiRefNet-lite (https://github.com/ZhengPeng7/BiRefNet, MIT), as ONNX
    /// from https://huggingface.co/onnx-community/BiRefNet_lite-ONNX, pinned
    /// to one revision
    pub const BIREFNET: Download = Download {
        url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model.onnx",
        sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
        size: 224_005_088,
        file: "birefnet-lite.onnx",
        entry: None,
    };

    /// SAM 2.1 Hiera Tiny (https://github.com/facebookresearch/sam2, Apache
    /// 2.0), as ONNX from https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX,
    /// pinned to one revision: the image encoder, quantized to 8 bits, and
    /// the prompt encoder and mask decoder. Their weights are in files of
    /// their own, which keep the names the models refer to them by
    macro_rules! sam {
        ($file:literal) => {
            concat!("https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/814a066640debee5a91e70aa401fb8e17e030503/onnx/", $file)
        };
    }
    pub const SAM_ENCODER: Download = Download {
        url: sam!("vision_encoder_int8.onnx"),
        sha256: "d848e08b747ba44ee59b31246988528d5ecc67d1e1c0a2f5c08395c86d92176f",
        size: 440_423,
        file: "sam2.1-tiny/vision_encoder_int8.onnx",
        entry: None,
    };
    const SAM_ENCODER_DATA: Download = Download {
        url: sam!("vision_encoder_int8.onnx_data"),
        sha256: "4359d45f8aafcbc69f945e714af7fb06b74b24c753b5af86b6a230ecd0e737bc",
        size: 52_573_088,
        file: "sam2.1-tiny/vision_encoder_int8.onnx_data",
        entry: None,
    };
    pub const SAM_DECODER: Download = Download {
        url: sam!("prompt_encoder_mask_decoder.onnx"),
        sha256: "874414704c5d686db7d206a35f6e15d26563d50c8c4468fccc6739bd7e491dcf",
        size: 213_114,
        file: "sam2.1-tiny/prompt_encoder_mask_decoder.onnx",
        entry: None,
    };
    const SAM_DECODER_DATA: Download = Download {
        url: sam!("prompt_encoder_mask_decoder.onnx_data"),
        sha256: "e9874d900dd4134ed60eab1e97910327c2419e0b2954485d8fd6e7f1a1470f47",
        size: 20_958_208,
        file: "sam2.1-tiny/prompt_encoder_mask_decoder.onnx_data",
        entry: None,
    };

    /// 4xNomosWebPhoto_RealPLKSR by Philip Hofmann
    /// (https://github.com/Phhofm/models, CC BY 4.0), a RealPLKSR model
    /// trained on real photos from the web to make them 4 times as large
    /// keeping their texture and grain, as ONNX from its author's release
    pub const NOMOS: Download = Download {
        url: "https://github.com/Phhofm/models/releases/download/4xNomosWebPhoto_RealPLKSR/4xNomosWebPhoto_RealPLKSR_fp32_opset17.onnx",
        sha256: "146669e66cd3b22a4b97b0cf83f9bb2bcf20cd4ffd51fe76f91b95a4a8002df6",
        size: 29_805_849,
        file: "4xNomosWebPhoto_RealPLKSR.onnx",
        entry: None,
    };

    /// Real-ESRGAN's compact general model, realesr-general-x4v3
    /// (https://github.com/xinntao/Real-ESRGAN, BSD 3-Clause), for Upscale's
    /// Fast, as ONNX from
    /// https://huggingface.co/CoderViking/realesr-general-x4v3-onnx, pinned
    /// to one revision
    pub const REAL_ESRGAN: Download = Download {
        url: "https://huggingface.co/CoderViking/realesr-general-x4v3-onnx/resolve/c6a971706797c7502945a2b4c4274fce4900d4ab/realesr-general-x4v3.onnx",
        sha256: "1940a93ee08283a0a7286183186357b1688fe9fa8ede74604b424586aaddf112",
        size: 4_866_417,
        file: "realesr-general-x4v3.onnx",
        entry: None,
    };

    /// Real-ESRGAN's x4plus anime 6B (https://github.com/xinntao/Real-ESRGAN,
    /// BSD 3-Clause), for Upscale's Illustration, trained on drawings, so
    /// lines and flat color stay clean, as ONNX from
    /// https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b,
    /// converted reproducibly from the official weights, pinned to one
    /// revision
    pub const REAL_ESRGAN_ART: Download = Download {
        url: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b/resolve/c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96/model.onnx",
        sha256: "9a029dae374b2cd4c3eb2dbbed857e22e6d785687c767aa12828e7356b9fb378",
        size: 17_939_975,
        file: "RealESRGAN_x4plus_anime_6B.onnx",
        entry: None,
    };

    /// A model and what Ligma says about it
    pub struct Model {
        /// As Settings names it
        pub name: &'static str,
        files: &'static [&'static Download],
        /// What it's for, and the model, as the prompt to download it says
        doing: &'static str,
        model: &'static str,
        title: &'static str,
        /// Figma's toast while it downloads, and once it's done
        progress: &'static str,
        after: &'static str,
        /// Percent downloaded, while it downloads
        downloading: Mutex<Option<u8>>,
        /// How many times Settings' Cancel was chosen, so a job waiting on
        /// a download that's cancelled stops too, rather than asking again
        cancels: AtomicU32,
        /// Jobs waiting on it, told how far its download has got: tab and
        /// job
        watchers: Mutex<Vec<(u32, u64)>>,
    }

    pub static BACKGROUND: Model = Model {
        name: "background",
        files: &[&BIREFNET],
        doing: "Removing backgrounds",
        model: "BiRefNet",
        title: "Download Background Model",
        progress: "Downloading the background model…",
        after: "Removing background…",
        downloading: Mutex::new(None),
        cancels: AtomicU32::new(0),
        watchers: Mutex::new(Vec::new()),
    };

    pub static OBJECTS: Model = Model {
        name: "objects",
        files: &[&SAM_ENCODER, &SAM_ENCODER_DATA, &SAM_DECODER, &SAM_DECODER_DATA],
        doing: "Selecting objects",
        model: "SAM 2.1",
        title: "Download Object Model",
        progress: "Downloading the object model…",
        after: "Reading the image…",
        downloading: Mutex::new(None),
        cancels: AtomicU32::new(0),
        watchers: Mutex::new(Vec::new()),
    };

    pub static UPSCALE: Model = Model {
        name: "upscale",
        files: &[&NOMOS],
        doing: "Upscaling photos",
        model: "4xNomosWebPhoto",
        title: "Download Photo Upscale Model",
        progress: "Downloading the photo upscale model…",
        after: "Upscaling…",
        downloading: Mutex::new(None),
        cancels: AtomicU32::new(0),
        watchers: Mutex::new(Vec::new()),
    };

    pub static UPSCALE_FAST: Model = Model {
        name: "upscale-fast",
        files: &[&REAL_ESRGAN],
        doing: "Fast upscaling",
        model: "Real-ESRGAN",
        title: "Download Fast Upscale Model",
        progress: "Downloading the fast upscale model…",
        after: "Upscaling…",
        downloading: Mutex::new(None),
        cancels: AtomicU32::new(0),
        watchers: Mutex::new(Vec::new()),
    };

    pub static UPSCALE_ART: Model = Model {
        name: "upscale-art",
        files: &[&REAL_ESRGAN_ART],
        doing: "Upscaling illustrations",
        model: "Real-ESRGAN",
        title: "Download Illustration Upscale Model",
        progress: "Downloading the illustration upscale model…",
        after: "Upscaling…",
        downloading: Mutex::new(None),
        cancels: AtomicU32::new(0),
        watchers: Mutex::new(Vec::new()),
    };

    /// Every model, for what they share
    pub const ALL: [&Model; 5] = [&BACKGROUND, &OBJECTS, &UPSCALE, &UPSCALE_FAST, &UPSCALE_ART];

    /// The folder in the models folder with what Core ML made of them
    #[cfg(target_os = "macos")]
    pub const PREPARED: &str = "coreml";

    /// How long an AI tool doesn't ask again for a model that was declined
    const DECLINED: Duration = Duration::from_secs(10 * 60);

    /// The models an AI tool asked the person for: when they declined, or
    /// None until they answer
    static OFFERED: Mutex<Vec<(&str, Option<Instant>)>> = Mutex::new(Vec::new());

    /// Why a model isn't there to use
    pub enum Missing {
        /// The person didn't want it downloaded, or cancelled it
        Cancelled,
        Failed,
    }

    /// Held while a model is looked for, downloaded, loaded, used or
    /// removed, so two images wait for one download and it isn't removed
    /// while in use
    static LOCK: Mutex<()> = Mutex::new(());

    pub fn lock() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn folder(app: &AppHandle) -> Result<PathBuf, String> {
        Ok(app.path().app_local_data_dir().map_err(|error| error.to_string())?.join("models"))
    }

    /// While a job waits on a model, it's told how far its download has got
    struct Watching(&'static Model, u32, u64);

    impl Drop for Watching {
        fn drop(&mut self) {
            self.0.watchers.lock().unwrap().retain(|&watcher| watcher != (self.1, self.2));
        }
    }

    impl Model {
        /// Everything it needs, ONNX Runtime first on macOS
        fn downloads(&self) -> impl Iterator<Item = &'static Download> + '_ {
            #[cfg(target_os = "macos")]
            let runtime = Some(&RUNTIME);
            #[cfg(not(target_os = "macos"))]
            let runtime: Option<&'static Download> = None;
            runtime.into_iter().chain(self.files.iter().copied())
        }

        fn installed(&self, folder: &Path) -> bool {
            self.downloads().all(|download| folder.join(download.file).is_file())
        }

        pub fn state(&self, app: &AppHandle) -> ModelState {
            let downloading = *self.downloading.lock().unwrap();
            let Ok(folder) = folder(app) else {
                return ModelState { supported: true, downloading, ..Default::default() };
            };
            let installed = self.installed(&folder);
            let bytes = if installed {
                self.downloads()
                    .filter_map(|download| std::fs::metadata(folder.join(download.file)).ok())
                    .map(|metadata| metadata.len())
                    .sum()
            } else {
                self.downloads().map(|download| download.size).sum()
            };
            ModelState { supported: true, installed, bytes, downloading }
        }

        fn tell_watchers(&self, app: &AppHandle, text: &str) {
            let watchers = self.watchers.lock().unwrap().clone();
            for (tab, job) in watchers {
                crate::handoff::progress(app, tab, job, text);
            }
        }

        /// The models folder, once the model is in it, for `job` in tab
        /// `tab`, which is told how its download goes. Asks first. Holds the
        /// lock while it's used. A download it starts stops once every job
        /// waiting on it is cancelled
        pub fn ensure(&'static self, app: &AppHandle, tab: u32, job: u64) -> Result<(MutexGuard<'static, ()>, PathBuf), Missing> {
            self.watchers.lock().unwrap().push((tab, job));
            let _watching = Watching(self, tab, job);
            let cancels = self.cancels.load(Ordering::SeqCst);
            let held = lock();
            let cancelled = || crate::handoff::cancelled(tab, job);
            if cancelled() {
                return Err(Missing::Cancelled);
            }
            let folder = folder(app).map_err(|error| failed(self, error))?;
            if !self.installed(&folder) {
                if self.cancels.load(Ordering::SeqCst) != cancels || !self.ask(app, &folder, false) || cancelled() {
                    return Err(Missing::Cancelled);
                }
                match self.download(app, &folder, true) {
                    Ok(()) => {}
                    Err(None) => return Err(Missing::Cancelled),
                    Err(Some(error)) => {
                        self.download_failed(app, &error);
                        return Err(failed(self, error));
                    }
                }
            }
            Ok((held, folder))
        }

        /// See `super::offer`
        pub fn offer(&'static self, app: &AppHandle) -> Result<(), String> {
            let folder = folder(app)?;
            if self.installed(&folder) {
                return Ok(());
            }
            let (doing, name) = (self.doing, self.title.trim_start_matches("Download ").to_lowercase());
            if let Some(percent) = *self.downloading.lock().unwrap() {
                return Err(format!("{doing} needs the {name}, which Ligma is downloading: {percent}% so far. Nothing was changed. Do the rest, then try again."));
            }
            let mut offered = OFFERED.lock().unwrap();
            offered.retain(|(_, declined)| declined.is_none_or(|at| at.elapsed() < DECLINED));
            match offered.iter().find(|(offered, _)| *offered == self.name) {
                Some((_, Some(_))) => return Err(format!("{doing} needs the {name}, which the user chose not to download. Nothing was changed. They can still get it in Ligma's Settings, under Images.")),
                Some((_, None)) => {}
                None => {
                    offered.push((self.name, None));
                    let app = app.clone();
                    std::thread::spawn(move || {
                        // Until it's downloaded, as another job would have it
                        // wait, or not start at all
                        let _held = lock();
                        // Another job may have got it meanwhile
                        let wanted = self.installed(&folder) || self.ask(&app, &folder, true);
                        {
                            let mut offered = OFFERED.lock().unwrap();
                            offered.retain(|(offered, _)| *offered != self.name);
                            if !wanted {
                                offered.push((self.name, Some(Instant::now())));
                            }
                        }
                        if wanted {
                            self.get(&app);
                        }
                    });
                }
            }
            Err(format!("{doing} needs the {name}, which Ligma downloads once. The user is being asked in Ligma whether to. Nothing was changed. Do the rest, then try again."))
        }

        /// Downloads it, unless it's there or on its way
        pub fn install(&'static self, app: &AppHandle) {
            let app = app.clone();
            std::thread::spawn(move || {
                let Ok(_held) = LOCK.try_lock() else {
                    return;
                };
                self.get(&app);
            });
        }

        /// Downloads it if it isn't there, for one who holds the lock, and
        /// says so if that fails
        fn get(&self, app: &AppHandle) {
            let result = folder(app).map_err(Some).and_then(|folder| {
                if self.installed(&folder) {
                    return Ok(());
                }
                self.download(app, &folder, false)
            });
            if let Err(Some(error)) = result {
                log::warn!("{}: {error}", self.model);
                self.download_failed(app, &error);
            }
        }

        pub fn cancel(&self) {
            self.cancels.fetch_add(1, Ordering::SeqCst);
        }

        /// Removes it, once it's not in use. On macOS ONNX Runtime goes too,
        /// unless another model needs it
        pub fn uninstall(&'static self, app: &AppHandle) {
            let app = app.clone();
            std::thread::spawn(move || {
                if self.name == OBJECTS.name {
                    crate::objects::unload();
                }
                let _held = lock();
                if let Ok(folder) = folder(&app) {
                    // Made again for the others when they're next used
                    #[cfg(target_os = "macos")]
                    let _ = std::fs::remove_dir_all(folder.join(PREPARED));
                    let others = ALL.into_iter().filter(|other| other.name != self.name);
                    let shared = others.filter(|other| other.installed(&folder)).flat_map(|other| other.downloads()).collect::<Vec<_>>();
                    for download in self.downloads().filter(|download| !shared.iter().any(|kept| kept.file == download.file)) {
                        let path = folder.join(download.file);
                        if let Err(error) = std::fs::remove_file(&path) {
                            if error.kind() != std::io::ErrorKind::NotFound {
                                log::warn!("Couldn't remove {}: {error}", path.display());
                            }
                        }
                    }
                }
                for model in ALL {
                    super::show_state(&app, model.name);
                }
            });
        }

        fn download_failed(&self, app: &AppHandle, error: &str) {
            let name = self.title.trim_start_matches("Download ").to_lowercase();
            crate::prompt::show(app, "Download Failed", format!("Couldn't download the {name}: {error}"), &["OK"], |_| {});
        }

        /// Whether the person agrees to download it, and ONNX Runtime with
        /// it on macOS if it's not there yet. `unasked` when it's an AI tool
        /// that wants it
        fn ask(&self, app: &AppHandle, folder: &Path, unasked: bool) -> bool {
            let megabytes = |bytes: u64| (bytes as f64 / 1e6).round();
            let own = megabytes(self.files.iter().map(|download| download.size).sum());
            let missing: u64 =
                self.downloads().filter(|download| !folder.join(download.file).is_file()).map(|download| download.size).sum();
            let runtime = self.files.iter().map(|download| download.size).sum::<u64>() < missing;
            let (doing, model) = (self.doing, self.model);
            // Upscale's model is on GitHub, the others on Hugging Face
            let host = if self.files.iter().all(|download| download.url.starts_with("https://github.com/")) { "GitHub" } else { "Hugging Face" };
            let message = if !cfg!(target_os = "macos") {
                let device = if cfg!(windows) { "this PC" } else { "this computer" };
                format!("{doing} on {device} needs {model}, a {own} MB model that Ligma downloads once from {host}. You can remove it in Settings.")
            } else if runtime {
                format!(
                    "{doing} with {model} needs the {own} MB model and ONNX Runtime to run it, {} MB in all, that Ligma downloads once from {}. You can remove them in Settings.",
                    megabytes(missing),
                    if host == "GitHub" { "GitHub" } else { "Hugging Face and GitHub" }
                )
            } else {
                format!("{doing} with {model} needs a {own} MB model that Ligma downloads once from {host}. You can remove it in Settings.")
            };
            let (send, receive) = mpsc::channel();
            let show = if unasked { crate::prompt::show_unasked } else { crate::prompt::show };
            show(app, self.title, message, &["Cancel", "Download"], move |choice| {
                let _ = send.send(choice == Some(1));
            });
            receive.recv().unwrap_or(false)
        }

        /// Downloads what's missing into `folder`, telling Settings and the
        /// jobs waiting how far it's got. `Err(None)` when cancelled in
        /// Settings, or, `for_jobs`, once every job waiting is
        fn download(&self, app: &AppHandle, folder: &Path, for_jobs: bool) -> Result<(), Option<String>> {
            let cancels = self.cancels.load(Ordering::SeqCst);
            let stopped = || {
                self.cancels.load(Ordering::SeqCst) != cancels
                    || for_jobs && self.watchers.lock().unwrap().iter().all(|&(tab, job)| crate::handoff::cancelled(tab, job))
            };
            let missing: Vec<&Download> = self.downloads().filter(|download| !folder.join(download.file).is_file()).collect();
            let total = missing.iter().map(|download| download.size).sum::<u64>().max(1);
            let mut before = 0;
            let mut told = None;
            let mut report = |got: u64| {
                let percent = (got * 100 / total).min(100) as u8;
                if *self.downloading.lock().unwrap() != Some(percent) {
                    *self.downloading.lock().unwrap() = Some(percent);
                    super::show_state(app, self.name);
                }
                // In steps of 5%, so Figma's toast isn't redrawn too often
                if told != Some(percent / 5) {
                    told = Some(percent / 5);
                    self.tell_watchers(app, &format!("{} {}%", self.progress, percent / 5 * 5));
                }
            };
            report(0);
            let mut result = Ok(());
            for download in missing {
                let path = folder.join(download.file);
                result = std::fs::create_dir_all(path.parent().unwrap_or(folder)).map_err(|error| Some(error.to_string()));
                if result.is_ok() {
                    result = self.fetch(download, &path, &stopped, &mut |got| report(before + got));
                }
                if result.is_err() {
                    break;
                }
                before += download.size;
            }
            *self.downloading.lock().unwrap() = None;
            // ONNX Runtime may now be there for the other models too
            for model in ALL {
                super::show_state(app, model.name);
            }
            if result.is_ok() {
                self.tell_watchers(app, self.after);
            }
            result
        }

        /// Downloads `download` to `path`, through a `.part` file that's
        /// only kept once its hash matches. `Err(None)` once `stopped`
        fn fetch(
            &self,
            download: &Download,
            path: &Path,
            stopped: &dyn Fn() -> bool,
            report: &mut impl FnMut(u64),
        ) -> Result<(), Option<String>> {
            let part = path.with_file_name(format!("{}.part", path.file_name().unwrap_or_default().to_string_lossy()));
            let result = tauri::async_runtime::block_on(async {
                let error = |error: &dyn std::fmt::Display| Some(error.to_string());
                let client = reqwest::Client::builder().tls_backend_native().build().map_err(|e| error(&e))?;
                let mut response = client
                    .get(download.url)
                    .send()
                    .await
                    .and_then(|response| response.error_for_status())
                    .map_err(|e| error(&e))?;
                let mut file = File::create(&part).map_err(|e| error(&e))?;
                let mut hash = Sha256::new();
                let mut got = 0u64;
                while let Some(chunk) = response.chunk().await.map_err(|e| error(&e))? {
                    if stopped() {
                        return Err(None);
                    }
                    file.write_all(&chunk).map_err(|e| error(&e))?;
                    hash.update(&chunk);
                    got += chunk.len() as u64;
                    report(got.min(download.size));
                }
                file.sync_all().map_err(|e| error(&e))?;
                if format!("{:x}", hash.finalize()) != download.sha256 {
                    return Err(Some("the file didn't match".to_owned()));
                }
                Ok(())
            });
            let result = result.and_then(|()| match download.entry {
                Some(entry) => extract(&part, entry, path).map_err(Some),
                None => std::fs::rename(&part, path).map_err(|error| Some(error.to_string())),
            });
            let _ = std::fs::remove_file(&part);
            result
        }
    }

    fn failed(model: &Model, error: impl std::fmt::Display) -> Missing {
        log::warn!("{}: {error}", model.model);
        Missing::Failed
    }

    /// Takes `entry` out of the .tgz `archive`, into `path`
    #[cfg(target_os = "macos")]
    fn extract(archive: &Path, entry: &str, path: &Path) -> Result<(), String> {
        let temp = path.with_extension("tmp");
        let result = (|| {
            let archive = File::open(archive).map_err(|error| error.to_string())?;
            let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
            for file in archive.entries().map_err(|error| error.to_string())? {
                let mut file = file.map_err(|error| error.to_string())?;
                if file.path().map_err(|error| error.to_string())?.as_ref() == Path::new(entry) {
                    file.unpack(&temp).map_err(|error| error.to_string())?;
                    return std::fs::rename(&temp, path).map_err(|error| error.to_string());
                }
            }
            Err("ONNX Runtime wasn't in the download".to_owned())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result
    }

    #[cfg(not(target_os = "macos"))]
    fn extract(_: &Path, _: &str, _: &Path) -> Result<(), String> {
        Err("ONNX Runtime is linked in here, nothing to extract".to_owned())
    }

    /// ONNX Runtime, loaded from `folder` on macOS. Once loaded it stays,
    /// even if the files are removed
    pub fn environment(folder: &Path) -> Result<&'static Environment, String> {
        static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
        if let Some(environment) = ENVIRONMENT.get() {
            return Ok(environment);
        }
        #[cfg(target_os = "macos")]
        let builder = ort::init_from(folder.join(RUNTIME.file)).map_err(|error| error.to_string())?;
        #[cfg(not(target_os = "macos"))]
        let builder = {
            let _ = folder;
            ort::init()
        };
        let environment = builder.with_name("ligma").build().map_err(|error| error.to_string())?;
        Ok(ENVIRONMENT.get_or_init(|| environment))
    }
}
