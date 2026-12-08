//! Email login with a six-digit code. The address is used only to send the code;
//! the database keeps an HMAC of it (`account.email_hash`), which finds the account
//! but can't be turned back into an address or mailed.

use hmac::{Hmac, Mac};
use rand::{RngCore, rngs::OsRng};
use sha2::Sha256;

use crate::{
    AppState,
    api::{Device, new_account},
    error::{ApiError, ApiResult},
    now, token,
};

const CODE_TTL: i64 = 15 * 60;
const MAX_ATTEMPTS: i32 = 5;
/// One code per device per minute, and at most five per address per hour, so a
/// stranger can't flood someone's inbox.
const RESEND_AFTER: i64 = 60;
const PER_EMAIL_PER_HOUR: i64 = 5;

/// Lowercased and trimmed, or `None` if it can't be an address.
pub fn normalize(email: &str) -> Option<String> {
    let e = email.trim().to_lowercase();
    let (local, domain) = e.split_once('@')?;
    let ok = !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && e.len() <= 254
        && !e.chars().any(char::is_whitespace);
    ok.then_some(e)
}

pub fn email_hash(key: &[u8], email: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(email.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

fn code_hash(device_id: &str, code: &str) -> String {
    token::hash_secret(&format!("{device_id}:{code}"))
}

/// `email`, normalized, if it is the address this device's account signed in with.
/// Lets the app mail the giver without ever storing their address.
pub async fn own_address(s: &AppState, dev: &Device, email: &str) -> ApiResult<String> {
    let email = normalize(email).ok_or(ApiError::BadRequest("invalid email"))?;
    let mine: Option<String> = sqlx::query_scalar("SELECT email_hash FROM account WHERE id = $1")
        .bind(&dev.account_id)
        .fetch_one(&s.db)
        .await?;
    if mine.as_deref() != Some(email_hash(&s.email_key, &email).as_str()) {
        return Err(ApiError::BadRequest("not your address"));
    }
    Ok(email)
}

/// Mails a fresh code to `email` for this device.
pub async fn start(s: &AppState, dev: &Device, email: &str) -> ApiResult<()> {
    let email = normalize(email).ok_or(ApiError::BadRequest("invalid email"))?;
    let hash = email_hash(&s.email_key, &email);
    let t = now();
    let (recent, mine): (i64, bool) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE email_hash = $1 AND created_at > $2), \
         COALESCE(BOOL_OR(device_id = $3 AND created_at > $4), false) \
         FROM login_code WHERE email_hash = $1 OR device_id = $3",
    )
    .bind(&hash)
    .bind(t - 3600)
    .bind(&dev.id)
    .bind(t - RESEND_AFTER)
    .fetch_one(&s.db)
    .await?;
    if mine || recent >= PER_EMAIL_PER_HOUR {
        return Err(ApiError::TooMany("wait before asking for another code"));
    }
    let code = format!("{:06}", OsRng.next_u32() % 1_000_000);
    sqlx::query(
        "INSERT INTO login_code (device_id, email_hash, code_hash, attempts, created_at, expires_at) \
         VALUES ($1, $2, $3, 0, $4, $5) \
         ON CONFLICT (device_id) DO UPDATE SET email_hash = $2, code_hash = $3, attempts = 0, \
         created_at = $4, expires_at = $5",
    )
    .bind(&dev.id)
    .bind(&hash)
    .bind(code_hash(&dev.id, &code))
    .bind(t)
    .bind(t + CODE_TTL)
    .execute(&s.db)
    .await?;
    s.mailer.send_code(&email, &code).await.map_err(|e| {
        tracing::warn!(error = %e, "could not send login code");
        ApiError::Unavailable("could not send the email")
    })
}

/// Checks the code and joins this device to the email's account. An anonymous
/// device brings its gifts along; a device logged in to another email does not.
pub async fn verify(s: &AppState, dev: &Device, code: &str) -> ApiResult<()> {
    let row: Option<(String, String, i32, i64)> = sqlx::query_as(
        "UPDATE login_code SET attempts = attempts + 1 WHERE device_id = $1 \
         RETURNING email_hash, code_hash, attempts, expires_at",
    )
    .bind(&dev.id)
    .fetch_optional(&s.db)
    .await?;
    let (hash, expected, attempts, expires_at) =
        row.ok_or(ApiError::BadRequest("no code requested"))?;
    if attempts > MAX_ATTEMPTS || expires_at < now() {
        sqlx::query("DELETE FROM login_code WHERE device_id = $1")
            .bind(&dev.id)
            .execute(&s.db)
            .await?;
        return Err(ApiError::BadRequest("code expired"));
    }
    let given = code_hash(&dev.id, code.trim());
    if !crate::api::constant_eq(given.as_bytes(), expected.as_bytes()) {
        return Err(ApiError::BadRequest("wrong code"));
    }

    let mut tx = s.db.begin().await?;
    let deleted = sqlx::query("DELETE FROM login_code WHERE device_id = $1 AND code_hash = $2")
        .bind(&dev.id)
        .bind(&expected)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::BadRequest("code expired")); // used by a concurrent request
    }
    let existing: Option<String> =
        sqlx::query_scalar("SELECT id FROM account WHERE email_hash = $1 FOR UPDATE")
            .bind(&hash)
            .fetch_optional(&mut *tx)
            .await?;
    match existing {
        Some(acc) if acc == dev.account_id => {}
        Some(acc) if !dev.signed_in => {
            // Move the anonymous account's gifts over. A share the account already
            // has in the same gift stays behind rather than being double-counted.
            for sql in [
                "UPDATE gift SET account_id = $1 WHERE account_id = $2",
                "UPDATE contribution SET account_id = $1 WHERE account_id = $2 \
                 AND gift_id NOT IN (SELECT gift_id FROM contribution WHERE account_id = $1)",
                "UPDATE device SET account_id = $1 WHERE account_id = $2",
            ] {
                sqlx::query(sql)
                    .bind(&acc)
                    .bind(&dev.account_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        Some(acc) => move_device(&mut tx, &dev.id, &acc).await?,
        None if !dev.signed_in => {
            sqlx::query("UPDATE account SET email_hash = $1 WHERE id = $2")
                .bind(&hash)
                .bind(&dev.account_id)
                .execute(&mut *tx)
                .await?;
        }
        None => {
            let acc = new_account(&mut tx).await?;
            sqlx::query("UPDATE account SET email_hash = $1 WHERE id = $2")
                .bind(&hash)
                .bind(&acc)
                .execute(&mut *tx)
                .await?;
            move_device(&mut tx, &dev.id, &acc).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// The device gets a new anonymous account; the email's account keeps the gifts.
pub async fn logout(s: &AppState, dev: &Device) -> ApiResult<()> {
    let mut tx = s.db.begin().await?;
    let acc = new_account(&mut tx).await?;
    move_device(&mut tx, &dev.id, &acc).await?;
    tx.commit().await?;
    Ok(())
}

async fn move_device(
    tx: &mut sqlx::PgConnection,
    device_id: &str,
    account_id: &str,
) -> ApiResult<()> {
    sqlx::query("UPDATE device SET account_id = $1 WHERE id = $2")
        .bind(account_id)
        .bind(device_id)
        .execute(tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_addresses() {
        assert_eq!(
            normalize("  Ola.Nordmann@Example.NO "),
            Some("ola.nordmann@example.no".into())
        );
        for bad in [
            "",
            "ola",
            "ola@",
            "@example.no",
            "ola@no",
            "ola@.no",
            "o la@example.no",
            "a@b@c.no",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }

    #[test]
    fn hash_depends_on_key() {
        assert_eq!(email_hash(b"k", "a@b.no"), email_hash(b"k", "a@b.no"));
        assert_ne!(email_hash(b"k", "a@b.no"), email_hash(b"other", "a@b.no"));
    }
}
