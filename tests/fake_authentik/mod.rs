//! A stand-in for what the hub does inside an Authentik container.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};

use app::config::hub::Hub;
use app::models::{PendingAdmin, Service};
use app::support::authentik_shell::{Answer, AuthentikShell, Completion, Identity};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::Value;

/// An Authentik that keeps its answers and counts what was asked of it.
pub struct FakeAuthentik {
    pub people: Mutex<bool>,
    pub refuses_admin: Mutex<Option<String>>,
    pub forgets_admin: Mutex<Option<String>>,
    pub keeps_akadmin: Mutex<Option<String>>,
    pub never_starts: Mutex<Option<String>>,
    pub replaced: Mutex<Option<String>>,
    pub akadmin_replaced_by: Mutex<Vec<String>>,
    /// Usernames with the password each was made with.
    pub admins: Mutex<Vec<(String, String)>>,
    pub scripts: Mutex<Vec<String>>,
    pub completed: Mutex<Completion>,
    /// Waits here twice, for a test to change things in between.
    pub pauses_at: Mutex<Option<(&'static str, Arc<tokio::sync::Barrier>)>>,
    pub outpost: Mutex<Result<Option<SocketAddrV4>, String>>,
    /// Hostnames its outposts have not heard of yet; they guard every other one.
    pub unheard: Mutex<Vec<String>>,
    pub refuses_import: Mutex<Option<String>>,
    /// Who may sign in to each application, by its slug.
    pub groups: Mutex<BTreeMap<String, Vec<String>>>,
}

/// What the hub gave one of its scripts.
pub fn arguments(script: &str) -> Value {
    let line = script
        .lines()
        .find(|line| line.starts_with("ARGS = "))
        .expect("arguments");
    let literal = line.trim_start_matches("ARGS = json.loads(").trim_end_matches(')');
    let arguments: String = serde_json::from_str(literal).expect("one string");

    serde_json::from_str(&arguments).expect("JSON")
}

pub const OUTPOST: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(10, 213, 7, 2), 9000);

impl Default for FakeAuthentik {
    fn default() -> Self {
        Self {
            people: Mutex::default(),
            refuses_admin: Mutex::default(),
            forgets_admin: Mutex::default(),
            keeps_akadmin: Mutex::default(),
            never_starts: Mutex::default(),
            replaced: Mutex::default(),
            akadmin_replaced_by: Mutex::default(),
            admins: Mutex::default(),
            scripts: Mutex::default(),
            completed: Mutex::default(),
            pauses_at: Mutex::default(),
            outpost: Mutex::new(Ok(Some(OUTPOST))),
            unheard: Mutex::default(),
            refuses_import: Mutex::default(),
            groups: Mutex::default(),
        }
    }
}

impl FakeAuthentik {
    pub fn admins(&self) -> Vec<(String, String)> {
        self.admins.lock().unwrap().clone()
    }

    fn pause(&self, at: &str) -> impl Future<Output = ()> + Send + 'static {
        let pause = self.pauses_at.lock().unwrap().clone().filter(|(here, _)| *here == at);
        async move {
            if let Some((_, pause)) = pause {
                pause.wait().await;
                pause.wait().await;
            }
        }
    }

    pub fn scripts(&self) -> Vec<String> {
        self.scripts.lock().unwrap().clone()
    }
}

fn answer<'a, T: Send + 'a>(value: Result<T, String>) -> Answer<'a, T> {
    Box::pin(async move { value })
}

impl AuthentikShell for FakeAuthentik {
    fn started<'a>(&'a self, _: &'a Hub, _: &'a Service) -> Answer<'a, ()> {
        answer(match self.never_starts.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }

    fn is_pristine<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, bool> {
        answer(Ok(!*self.people.lock().unwrap()))
    }

    fn completed<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, Completion> {
        answer(Ok(self.completed.lock().unwrap().clone()))
    }

    fn create_admin<'a>(
        &'a self,
        _: &'a Hub,
        _: &'a Service,
        admin: &'a PendingAdmin,
        _: &'a str,
        _: Uuid,
    ) -> Answer<'a, ()> {
        if let Some(error) = self.refuses_admin.lock().unwrap().clone() {
            return answer(Err(error));
        }
        self.admins
            .lock()
            .unwrap()
            .push((admin.username.clone(), admin.password.clone()));
        let pause = self.pause("create");
        Box::pin(async move {
            pause.await;
            Ok(())
        })
    }

    fn verify_admin<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a PendingAdmin, _: &'a str) -> Answer<'a, String> {
        answer(match self.forgets_admin.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok("0c9d6f3e-admin".into()),
        })
    }

    fn retire_akadmin<'a>(&'a self, _: &'a Hub, _: &'a Service, admin_uuid: &'a str) -> Answer<'a, ()> {
        if let Some(error) = self.keeps_akadmin.lock().unwrap().clone() {
            return answer(Err(error));
        }
        self.akadmin_replaced_by.lock().unwrap().push(admin_uuid.to_owned());
        let pause = self.pause("retire");
        Box::pin(async move {
            pause.await;
            Ok(())
        })
    }

    fn identify<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, Identity> {
        answer(Ok(match self.replaced.lock().unwrap().clone() {
            Some(reason) => Identity::Different(reason),
            None => Identity::Same,
        }))
    }

    fn outpost<'a>(&'a self, _: &'a Hub, _: &'a Service) -> Answer<'a, Option<SocketAddrV4>> {
        answer(self.outpost.lock().unwrap().clone())
    }

    fn apply<'a>(&'a self, _: &'a Hub, _: &'a Service, script: &'a str) -> Answer<'a, Option<String>> {
        let asked = arguments(script);
        self.scripts.lock().unwrap().push(script.to_owned());
        if let Some(error) = self.refuses_import.lock().unwrap().clone() {
            return answer(Err(error));
        }
        let mut groups = self.groups.lock().unwrap();
        if let Some(gone) = asked["forget"].as_str() {
            groups.remove(gone);
        }
        let group = asked["access"].as_str().map(|slug| {
            // As `apply.py` does: only the admin, and only when the group is new.
            let admin = asked["admin"].as_str().expect("an admin").to_owned();
            groups.entry(slug.to_owned()).or_insert_with(|| vec![admin]);
            format!("group-of-{slug}")
        });
        let pause = self.pause("apply");
        Box::pin(async move {
            pause.await;
            Ok(group)
        })
    }

    fn guarded<'a>(&'a self, _: &'a Hub, _: &'a Service, hostnames: &'a [String]) -> Answer<'a, Vec<String>> {
        let unheard = self.unheard.lock().unwrap().clone();
        let mut heard = hostnames.to_vec();
        heard.retain(|hostname| !unheard.contains(hostname));
        answer(Ok(heard))
    }

    fn run<'a>(&'a self, _: &'a Hub, _: &'a Service, script: &'a str) -> Answer<'a, ()> {
        self.scripts.lock().unwrap().push(script.to_owned());
        answer(Ok(()))
    }
}

/// Stands in for the Authentik of every test that calls this.
pub fn fake(app: &Application) -> Arc<FakeAuthentik> {
    let fake = Arc::new(FakeAuthentik::default());
    app.swap_as(Arc::clone(&fake) as Arc<dyn AuthentikShell>);
    fake
}
