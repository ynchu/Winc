//! Secret Service（`org.freedesktop.secrets`）中的条目，经 D-Bus 的会话总线访问。
//!
//! 会话使用 `plain` 算法：内容在会话总线上不另行加密，总线只有当前用户的进程可以连接。条目带
//! `service`、`name` 两个属性，保存在默认的密钥环中。密钥环被锁住时由该服务显示解锁的提示。
//!
//! zbus 的接口是异步的，每个对外函数在调用线程上用 `zbus::block_on` 驱动一次完整的操作。

use std::collections::HashMap;

use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

use crate::portal::next_signal;

const BUS: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
/// 没有对象时接口返回的路径。
const NONE: &str = "/";

/// 接口中的一份秘密：会话、算法参数、内容和内容类型。
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// 到 Secret Service 的连接和已打开的会话。
struct Session {
    connection: Connection,
    path: OwnedObjectPath,
}

impl Session {
    async fn open() -> zbus::Result<Session> {
        let connection = Connection::session().await?;
        let service = proxy(&connection, ROOT, "Service").await?;
        let (_, path): (OwnedVariant, OwnedObjectPath) = service
            .call("OpenSession", &("plain", Variant::from("")))
            .await?;
        Ok(Session { connection, path })
    }

    async fn service(&self) -> zbus::Result<Proxy<'_>> {
        proxy(&self.connection, ROOT, "Service").await
    }

    /// 返回属性为 `attributes` 的条目；被锁住的条目先解锁，用户拒绝解锁的不返回。
    async fn search(&self, attributes: &HashMap<&str, &str>) -> zbus::Result<Vec<OwnedObjectPath>> {
        let (mut items, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self
            .service()
            .await?
            .call("SearchItems", &(attributes,))
            .await?;
        if !locked.is_empty() {
            items.extend(self.unlock(&locked).await?);
        }
        Ok(items)
    }

    /// 解锁 `objects`，返回已解锁的对象。
    async fn unlock(&self, objects: &[OwnedObjectPath]) -> zbus::Result<Vec<OwnedObjectPath>> {
        let (mut unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            self.service().await?.call("Unlock", &(objects,)).await?;
        if let Some(result) = self.prompt(&prompt).await? {
            let more = Vec::<OwnedObjectPath>::try_from(result).unwrap_or_default();
            unlocked.extend(more);
        }
        Ok(unlocked)
    }

    /// 显示提示 `prompt` 并等待用户答复，返回提示的结果；没有提示或用户取消时返回 `None`。
    async fn prompt(&self, prompt: &OwnedObjectPath) -> zbus::Result<Option<OwnedVariant>> {
        if prompt.as_str() == NONE {
            return Ok(None);
        }
        let prompt = proxy(&self.connection, prompt.as_str(), "Prompt").await?;
        let mut completed = prompt.receive_signal("Completed").await?;
        // 参数是父窗口的标识；不提供时提示不依附于窗口。
        prompt.call::<_, _, ()>("Prompt", &("",)).await?;
        let Some(message) = next_signal(&mut completed).await else {
            return Ok(None);
        };
        let (dismissed, result): (bool, OwnedVariant) = message.body().deserialize()?;
        Ok((!dismissed).then_some(result))
    }

    async fn secret(&self, item: &OwnedObjectPath) -> zbus::Result<String> {
        let item = proxy(&self.connection, item.as_str(), "Item").await?;
        let (_, _, value, _): Secret = item.call("GetSecret", &(&self.path,)).await?;
        String::from_utf8(value).map_err(|e| zbus::Error::Failure(e.to_string()))
    }

    /// 在默认的密钥环中创建服务 `service` 的条目，替换属性相同的条目。
    async fn create(&self, service: &str, name: &str, secret: &str) -> zbus::Result<()> {
        let collection: OwnedObjectPath = self
            .service()
            .await?
            .call("ReadAlias", &("default",))
            .await?;
        if collection.as_str() == NONE {
            return Err(zbus::Error::Failure("no default collection".to_owned()));
        }
        let label = format!("{service}: {name}");
        let mut properties: HashMap<&str, Variant<'_>> = HashMap::new();
        properties.insert("org.freedesktop.Secret.Item.Label", Variant::from(label));
        properties.insert(
            "org.freedesktop.Secret.Item.Attributes",
            Variant::from(attributes(service, Some(name))),
        );
        let secret = (
            ObjectPath::from(&self.path),
            Vec::<u8>::new(),
            secret.as_bytes(),
            "text/plain",
        );
        let collection = proxy(&self.connection, collection.as_str(), "Collection").await?;
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = collection
            .call("CreateItem", &(&properties, &secret, true))
            .await?;
        // 密钥环被锁住时返回提示：用户解锁后条目即已创建，取消时提示没有结果。
        if prompt.as_str() != NONE && self.prompt(&prompt).await?.is_none() {
            return Err(zbus::Error::Failure("dismissed".to_owned()));
        }
        Ok(())
    }
}

async fn proxy<'a>(
    connection: &Connection,
    path: &'a str,
    interface: &str,
) -> zbus::Result<Proxy<'a>> {
    let interface = format!("org.freedesktop.Secret.{interface}");
    Proxy::new(connection, BUS, path, interface).await
}

/// 返回服务 `service` 的条目的属性；`name` 为 `None` 时匹配该服务的全部条目。
fn attributes<'a>(service: &'a str, name: Option<&'a str>) -> HashMap<&'a str, &'a str> {
    let mut attributes = HashMap::from([("service", service)]);
    if let Some(name) = name {
        attributes.insert("name", name);
    }
    attributes
}

pub(super) fn available() -> bool {
    zbus::block_on(Session::open()).is_ok()
}

pub(super) fn get(service: &str, name: &str) -> Option<String> {
    zbus::block_on(async {
        let session = Session::open().await.ok()?;
        let items = session
            .search(&attributes(service, Some(name)))
            .await
            .ok()?;
        session.secret(items.first()?).await.ok()
    })
}

pub(super) fn set(service: &str, name: &str, secret: &str) -> bool {
    zbus::block_on(async {
        let session = Session::open().await.ok()?;
        session.create(service, name, secret).await.ok()
    })
    .is_some()
}

pub(super) fn delete(service: &str, name: &str) {
    zbus::block_on(async {
        let Ok(session) = Session::open().await else {
            return;
        };
        for item in session
            .search(&attributes(service, Some(name)))
            .await
            .unwrap_or_default()
        {
            if let Ok(item) = proxy(&session.connection, item.as_str(), "Item").await {
                let _ = item.call::<_, _, OwnedObjectPath>("Delete", &()).await;
            }
        }
    });
}

pub(super) fn names(service: &str) -> Vec<String> {
    zbus::block_on(async {
        let Ok(session) = Session::open().await else {
            return Vec::new();
        };
        let items = session
            .search(&attributes(service, None))
            .await
            .unwrap_or_default();
        let mut names = Vec::new();
        for item in &items {
            let Ok(item) = proxy(&session.connection, item.as_str(), "Item").await else {
                continue;
            };
            let Ok(mut found) = item
                .get_property::<HashMap<String, String>>("Attributes")
                .await
            else {
                continue;
            };
            if let Some(name) = found.remove("name") {
                names.push(name);
            }
        }
        names
    })
}
