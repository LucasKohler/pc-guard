use chrono::Utc;
use pc_guard_core::config::ProfileConfig;
use pc_guard_core::ports::{
    Alert, AlertSink, PowerEvent, PowerEventSource, ProfileApplyReport, ProfileBackend, Telemetry,
    TelemetrySource,
};
use pc_guard_core::state::ProfileSnapshot;

struct Dummy;

impl PowerEventSource for Dummy {
    fn poll_power_events(&self) -> anyhow::Result<Vec<PowerEvent>> {
        Ok(vec![PowerEvent {
            record_id: 7,
            event_id: 41,
            timestamp: Utc::now(),
            message: "queda".to_string(),
        }])
    }
}

impl TelemetrySource for Dummy {
    fn sample(&self) -> anyhow::Result<Telemetry> {
        Ok(Telemetry {
            cpu_temp_c: Some(70.0),
            gpu_temp_c: Some(60.0),
            fan_rpms: vec![1200],
        })
    }
}

impl AlertSink for Dummy {
    fn send(&self, _alert: &Alert) -> anyhow::Result<()> {
        Ok(())
    }
}

impl ProfileBackend for Dummy {
    fn list_profiles(&self) -> anyhow::Result<Vec<String>> {
        Ok(vec!["trabalho".to_string()])
    }

    fn apply(
        &self,
        profile: &ProfileConfig,
        dry_run: bool,
    ) -> anyhow::Result<ProfileApplyReport> {
        Ok(ProfileApplyReport {
            dry_run,
            actions: vec![format!(
                "power_plan:{}",
                profile.power_plan.as_deref().unwrap_or("nenhum")
            )],
        })
    }

    fn revert_profile(&self) -> anyhow::Result<()> {
        Ok(())
    }

    fn snapshot_current(&self) -> anyhow::Result<Option<ProfileSnapshot>> {
        Ok(None)
    }
}

#[test]
fn ports_are_implementable_and_profile_apply_returns_action_report() {
    let dummy = Dummy;
    assert_eq!(dummy.poll_power_events().unwrap().len(), 1);
    assert_eq!(dummy.sample().unwrap().max_temp_c(), Some(70.0));
    dummy
        .send(&Alert {
            title: "t".into(),
            message: "m".into(),
        })
        .unwrap();
    assert_eq!(dummy.list_profiles().unwrap(), vec!["trabalho"]);

    let profile = ProfileConfig {
        description: "Trabalho".into(),
        power_plan: Some("Equilibrado".into()),
        displays: vec![],
        launch_apps: vec![],
        close_apps: vec!["steam".into()],
    };
    let report = dummy.apply(&profile, true).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.actions, vec!["power_plan:Equilibrado"]);

    dummy.revert_profile().unwrap();
    assert!(dummy.snapshot_current().unwrap().is_none());
}
