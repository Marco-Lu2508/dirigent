//! Dictation settings pane (P5 PFM4): the provider picker. The choice is the server setting `voice.provider`. The pane
//! sends a merge patch through `act_settings::update` and shows the server's refusal next to the control. The local
//! model download button is not here: the server has no `voice/local-model` route yet, so it is left out.

use dirigent_types::VoiceProvider;
use leptos::ev::Event;
use leptos::prelude::*;

use crate::act_settings::{self, SettingErrors};
use crate::app::Ctx;
use crate::i18n::tr;
use crate::panel_settings::field_error;
use crate::voice::logic::{provider_patch, provider_tag};

/// The providers the picker offers, in the order of `VoiceProvider`.
const PROVIDERS: [VoiceProvider; 4] =
    [VoiceProvider::Local, VoiceProvider::OpenAi, VoiceProvider::Groq, VoiceProvider::Deepgram];

/// The settings path of the dictation provider.
const PATH: &str = "voice.provider";

/// The label of one provider option. Brand names are not translated.
fn option_label(provider: VoiceProvider) -> &'static str {
    match provider {
        VoiceProvider::Local => tr("voice.local"),
        VoiceProvider::OpenAi => "OpenAI",
        VoiceProvider::Groq => "Groq",
        VoiceProvider::Deepgram => "Deepgram",
    }
}

/// The provider picker. A change sends the patch at once; the server's answer replaces the stored settings.
#[component]
pub fn VoicePane(ctx: Ctx) -> impl IntoView {
    let errors: SettingErrors = RwSignal::new(None);
    let current = move || ctx.state.with(|s| s.settings.voice.provider);
    let on_change = move |ev: Event| {
        let value = event_target_value(&ev);
        if let Some(provider) = PROVIDERS.into_iter().find(|provider| provider_tag(*provider) == value) {
            act_settings::update(ctx, errors, PATH.to_owned(), provider_patch(provider));
        }
    };
    let options = PROVIDERS
        .into_iter()
        .map(|provider| {
            view! {
                <option value=provider_tag(provider) selected=move || current() == provider>
                    {option_label(provider)}
                </option>
            }
        })
        .collect_view();
    view! {
        <section class="settings-pane voice-pane" aria-labelledby="voice-title">
            <h3 id="voice-title">{tr("voice.title")}</h3>
            <label for="voice-provider">{tr("voice.provider")}</label>
            <select id="voice-provider" on:change=on_change>
                {options}
            </select>
            {field_error(errors, PATH.to_owned())}
        </section>
    }
}
