//! Começo do app e laço principal (eventos do Android, do OpenXR e quadros).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use android_activity::{AndroidApp, MainEvent, PollEvent};
use openxr as xr;

use crate::egl::Egl;
use crate::exibicao::ProximaExibicao;
use crate::registro;
use crate::tela::{ALTURA_VIDEO, DISTANCIA_M, LARGURA_M, LARGURA_VIDEO, altura_m};
use crate::{video, xr as abrir_xr};

/// Ponto de entrada chamado pela NativeActivity (via android-activity).
// O Android procura a função por este nome exato na biblioteca; `no_mangle` é
// atributo "unsafe" no Rust 2024 só porque dois símbolos iguais quebrariam o link.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    // Commit do build (o CI do GitHub passa `GITHUB_SHA`), para saber qual APK roda.
    let commit = option_env!("GITHUB_SHA")
        .and_then(|sha| sha.get(..7))
        .unwrap_or("local");
    registro::info(&format!(
        "BestaFera VRL {} (commit {commit}) abrindo",
        env!("CARGO_PKG_VERSION")
    ));
    match rodar(&app) {
        Ok(()) => registro::info("fechado"),
        Err(erro) => registro::erro(&format!("parou: {erro}")),
    }
}

fn rodar(app: &AndroidApp) -> Result<(), String> {
    // Ordem de criação = inverso da de liberação: EGL, OpenXR, thread do vídeo.
    let egl = Egl::new()?;
    let (mut xr_app, janela) = abrir_xr::abrir(app.vm_as_ptr(), app.activity_as_ptr(), &egl)?;

    let parar = Arc::new(AtomicBool::new(false));
    let exibicao = Arc::new(ProximaExibicao::new());
    let thread_video = video::iniciar(janela, Arc::clone(&parar), Arc::clone(&exibicao))
        .map_err(|e| format!("não abri a thread do vídeo: {e}"))?;

    let resultado = laco(app, &mut xr_app, &exibicao);

    // O decodificador para antes de a superfície da tela sumir.
    parar.store(true, Ordering::Relaxed);
    if thread_video.join().is_err() {
        registro::erro("a thread do vídeo caiu");
    }
    drop(xr_app);
    drop(egl);
    resultado
}

fn laco(app: &AndroidApp, x: &mut abrir_xr::Xr, exibicao: &ProximaExibicao) -> Result<(), String> {
    let altura = altura_m(LARGURA_VIDEO, ALTURA_VIDEO, LARGURA_M).ok_or("tamanho de vídeo zero")?;
    let pose = xr::Posef {
        orientation: xr::Quaternionf::IDENTITY,
        // OpenXR: -Z é para a frente; a tela fica centralizada na altura dos olhos.
        position: xr::Vector3f {
            x: 0.0,
            y: 0.0,
            z: -DISTANCIA_M,
        },
    };
    let largura_px = i32::try_from(LARGURA_VIDEO).map_err(|e| e.to_string())?;
    let altura_px = i32::try_from(ALTURA_VIDEO).map_err(|e| e.to_string())?;

    let mut eventos = xr::EventDataBuffer::new();
    let mut rodando = false;
    let mut sair = false;
    while !sair {
        // Eventos do Android: sem esperar quando a sessão roda (quem marca o ritmo é
        // o wait do OpenXR); parado, espera um pouco para não gastar bateria.
        let espera = if rodando {
            Duration::ZERO
        } else {
            Duration::from_millis(50)
        };
        app.poll_events(Some(espera), |evento| {
            if let PollEvent::Main(MainEvent::Destroy) = evento {
                sair = true;
            }
        });

        while let Some(evento) = x
            .instancia
            .poll_event(&mut eventos)
            .map_err(|e| format!("OpenXR: {e}"))?
        {
            match evento {
                xr::Event::SessionStateChanged(mudanca) => match mudanca.state() {
                    xr::SessionState::READY => {
                        x.sessao
                            .begin(xr::ViewConfigurationType::PRIMARY_STEREO)
                            .map_err(|e| format!("OpenXR: {e}"))?;
                        rodando = true;
                        registro::info("sessão rodando");
                    }
                    xr::SessionState::STOPPING => {
                        x.sessao.end().map_err(|e| format!("OpenXR: {e}"))?;
                        rodando = false;
                        exibicao.esquecer();
                        registro::info("sessão parada");
                    }
                    xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => sair = true,
                    _ => {}
                },
                xr::Event::InstanceLossPending(_) => sair = true,
                _ => {}
            }
        }
        if sair || !rodando {
            continue;
        }

        let estado = x.espera.wait().map_err(|e| format!("OpenXR: {e}"))?;
        // Próxima exibição prevista, para a thread do vídeo estimar quando cada
        // quadro aparece (medição de latência).
        let periodo = u64::try_from(estado.predicted_display_period.as_nanos()).ok();
        match (x.falta_ns(estado.predicted_display_time), periodo) {
            (Some(falta), Some(periodo)) if estado.should_render => {
                exibicao.gravar(falta, periodo);
            }
            _ => exibicao.esquecer(),
        }
        x.entrega.begin().map_err(|e| format!("OpenXR: {e}"))?;
        if !estado.should_render {
            x.entrega
                .end(
                    estado.predicted_display_time,
                    xr::EnvironmentBlendMode::OPAQUE,
                    &[],
                )
                .map_err(|e| format!("OpenXR: {e}"))?;
            continue;
        }
        let camada = xr::CompositionLayerQuad::new()
            .space(&x.espaco)
            .eye_visibility(xr::EyeVisibility::BOTH)
            .sub_image(
                xr::SwapchainSubImage::new()
                    .swapchain(&x.tela)
                    .image_rect(xr::Rect2Di {
                        offset: xr::Offset2Di { x: 0, y: 0 },
                        extent: xr::Extent2Di {
                            width: largura_px,
                            height: altura_px,
                        },
                    })
                    .image_array_index(0),
            )
            .pose(pose)
            .size(xr::Extent2Df {
                width: LARGURA_M,
                height: altura,
            });
        x.entrega
            .end(
                estado.predicted_display_time,
                xr::EnvironmentBlendMode::OPAQUE,
                &[&camada],
            )
            .map_err(|e| format!("OpenXR: {e}"))?;
    }
    Ok(())
}
