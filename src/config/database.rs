use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);

    database
        .add_connection(
            "mariadb",
            ConnectionConfig::new("mariadb://rizzy:rizzy@127.0.0.1:3306/rizzy"),
        )
        .add_connection(
            "sqlite",
            ConnectionConfig::new("sqlite://storage/app/database.sqlite?mode=rwc"),
        )
        .apply_env(env);

    database
}
