//! The entry point of the voice companion (P5 PFM5): a task the user confirmed by voice and a click.

use dirigent_drivers::ask::Clock;
use dirigent_types::{Actor, AskPolicy, ProjectId, SandboxPolicy, TaskBudget, TaskDraft, TaskId};

use super::git_port::GitPort;
use super::service::TaskService;
use crate::error::OrchError;
use crate::spawn::SessionSpawner;

/// Longest title taken from a spoken prompt, in characters.
const VOICE_TITLE_CHARS: usize = 80;
/// Title of a task whose prompt has no usable first line.
const VOICE_TITLE_FALLBACK: &str = "Voice task";

/// The card title of a voice task: the first non-blank line of the prompt without control characters, cut at
/// [`VOICE_TITLE_CHARS`] characters.
fn voice_title(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let clean: String = line.chars().filter(|c| !c.is_control()).take(VOICE_TITLE_CHARS).collect();
    let clean = clean.trim().to_owned();
    if clean.is_empty() { VOICE_TITLE_FALLBACK.to_owned() } else { clean }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Creates a draft task from a spoken request. The caller has already had the user's confirmation. The task
    /// uses the default budget, `fail_closed` questions and the required sandbox: a voice request can never turn the
    /// sandbox off. It calls [`TaskService::create`], so every rule and audit entry of a normal task applies.
    ///
    /// # Errors
    ///
    /// The errors of [`TaskService::create`].
    pub async fn create_from_voice(
        &self,
        project: ProjectId,
        prompt: &str,
        base_branch: &str,
        by: Actor,
    ) -> Result<TaskId, OrchError> {
        let draft = TaskDraft {
            project,
            title: voice_title(prompt),
            prompt: prompt.to_owned(),
            base_branch: base_branch.to_owned(),
            budget: TaskBudget::default(),
            ask: AskPolicy::FailClosed,
            sandbox: SandboxPolicy::Required,
        };
        self.create(draft, by).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_first_line_cut_to_the_limit() {
        assert_eq!(voice_title("\n  fix the login\nthen more"), "fix the login");
        assert_eq!(voice_title(&"a".repeat(200)).chars().count(), VOICE_TITLE_CHARS);
        assert_eq!(voice_title("   \n "), VOICE_TITLE_FALLBACK);
    }
}
