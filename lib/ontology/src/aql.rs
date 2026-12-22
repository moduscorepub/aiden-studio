//! Strictly read-only guardrailed `ArangoDB` AQL query builder for chat message
//! stores.
//!
//! Every query emitted by this module:
//! 1. Validates all collection and attribute identifiers against
//!    `^[A-Za-z_][A-Za-z0-9_]*$`.
//! 2. Uses parameterized `@bind_vars` exclusively (zero string interpolation of
//!    filter values).
//! 3. Passes [`assert_read_only_aql`] to reject `INSERT`, `UPDATE`, `REPLACE`,
//!    `REMOVE`, `UPSERT`, `DROP`, `TRUNCATE`, and `CREATE` case-insensitively.
//! 4. Enforces hard upper bounds on time window ([`MAX_WINDOW_HOURS`]), room
//!    count ([`MAX_ROOMS`]), and message count ([`MAX_MESSAGES`]).
//!
//! This module makes zero network calls.

use std::{collections::BTreeMap, sync::LazyLock};

use jiff::{Timestamp, tz::TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Hard upper bound on query time window length in hours.
pub const MAX_WINDOW_HOURS: i64 = 24;
/// Hard upper bound on candidate rooms returned by a single query.
pub const MAX_ROOMS: usize = 50;
/// Hard upper bound on chat messages returned by a single query.
pub const MAX_MESSAGES: usize = 1000;

const MS_PER_HOUR: i64 = 3_600_000;

static FORBIDDEN_AQL_RE: LazyLock<Regex> = LazyLock::new(|| {
	Regex::new(r"(?i)\b(INSERT|UPDATE|REPLACE|REMOVE|UPSERT|DROP|TRUNCATE|CREATE)\b")
		.expect("valid forbidden AQL regex")
});

static SAFE_IDENT_RE: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").expect("valid identifier regex"));

/// Errors produced when validating or building read-only `ArangoDB` AQL
/// queries.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum AqlError {
	/// A collection or attribute identifier contained unsafe characters.
	#[error("unsafe AQL identifier in '{field}': '{value}' (must match ^[A-Za-z_][A-Za-z0-9_]*$)")]
	UnsafeIdentifier {
		/// Schema configuration field name.
		field: &'static str,
		/// Rejected identifier string.
		value: String,
	},
	/// A query contained a forbidden write/DDL keyword.
	#[error("read-only AQL guard rejected mutation keyword '{keyword}'")]
	MutationKeywordRejected {
		/// Uppercased forbidden keyword detected.
		keyword: String,
	},
	/// The requested `[window_start, window_end]` interval was invalid.
	#[error("invalid AQL time window: {detail}")]
	InvalidTimeWindow {
		/// Failure explanation.
		detail: String,
	},
	/// The requested time window exceeded [`MAX_WINDOW_HOURS`].
	#[error("time window of {hours:.2}h exceeds hard guardrail of {max_hours}h")]
	WindowTooWide {
		/// Requested duration in hours.
		hours:     f64,
		/// Configured maximum hours.
		max_hours: i64,
	},
	/// A required selective filter (`salesperson_ids` or `external_firm_tokens`)
	/// was empty.
	#[error("at least one non-empty entry is required for '{field}'")]
	MissingFilter {
		/// Missing filter name.
		field: &'static str,
	},
	/// A room or message bound fell outside hard guardrails.
	#[error("bound '{field}' value {value} outside allowed range [{min}, {max}]")]
	BoundExceeded {
		/// Bound parameter name.
		field: &'static str,
		/// Requested value.
		value: usize,
		/// Minimum allowed value.
		min:   usize,
		/// Maximum allowed value.
		max:   usize,
	},
}

/// Collection and attribute schema mapping for `ArangoDB` chat stores.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArangoSchemaConfig {
	/// Collection holding chat message documents.
	pub messages_collection:        String,
	/// Collection holding chat room metadata documents.
	pub rooms_collection:           String,
	/// Collection holding firm directory documents.
	pub firms_collection:           String,
	/// Message attribute storing room identifier.
	pub msg_room_field:             String,
	/// Message attribute storing room display name.
	pub msg_room_name_field:        String,
	/// Message attribute storing room persistence type (`PERSISTENT` /
	/// `TRANSIENT`).
	pub msg_room_type_field:        String,
	/// Message attribute storing UTC event timestamp.
	pub msg_time_field:             String,
	/// Message attribute storing sender identifier.
	pub msg_sender_field:           String,
	/// Message attribute indicating internal vs external participant.
	pub msg_sender_internal_field:  String,
	/// Message attribute storing `Bloomberg` `sender_firm`.
	pub msg_sender_firm_field:      String,
	/// Message attribute storing `Bloomberg` numeric/string firm ID.
	pub msg_firm_id_field:          String,
	/// Message attribute storing message body text.
	pub msg_text_field:             String,
	/// Message primary document key field.
	pub msg_id_field:               String,
	/// Optional pre-normalized lowercase indexed firm-ID attribute.
	pub msg_firm_id_norm_field:     Option<String>,
	/// Optional pre-normalized lowercase indexed sender-firm attribute.
	pub msg_sender_firm_norm_field: Option<String>,
}

impl Default for ArangoSchemaConfig {
	fn default() -> Self {
		Self {
			messages_collection:        String::from("messages"),
			rooms_collection:           String::from("rooms"),
			firms_collection:           String::from("firms"),
			msg_room_field:             String::from("room_id"),
			msg_room_name_field:        String::from("room_name"),
			msg_room_type_field:        String::from("room_type"),
			msg_time_field:             String::from("event_time_utc"),
			msg_sender_field:           String::from("sender_id"),
			msg_sender_internal_field:  String::from("sender_is_internal"),
			msg_sender_firm_field:      String::from("sender_firm"),
			msg_firm_id_field:          String::from("bbg_firm_id"),
			msg_text_field:             String::from("body_text"),
			msg_id_field:               String::from("_key"),
			msg_firm_id_norm_field:     None,
			msg_sender_firm_norm_field: None,
		}
	}
}

impl ArangoSchemaConfig {
	/// Validates every configured collection and attribute identifier against
	/// `^[A-Za-z_][A-Za-z0-9_]*$`.
	pub fn validate(&self) -> Result<(), AqlError> {
		let required: [(&'static str, &str); 13] = [
			("messages_collection", &self.messages_collection),
			("rooms_collection", &self.rooms_collection),
			("firms_collection", &self.firms_collection),
			("msg_room_field", &self.msg_room_field),
			("msg_room_name_field", &self.msg_room_name_field),
			("msg_room_type_field", &self.msg_room_type_field),
			("msg_time_field", &self.msg_time_field),
			("msg_sender_field", &self.msg_sender_field),
			("msg_sender_internal_field", &self.msg_sender_internal_field),
			("msg_sender_firm_field", &self.msg_sender_firm_field),
			("msg_firm_id_field", &self.msg_firm_id_field),
			("msg_text_field", &self.msg_text_field),
			("msg_id_field", &self.msg_id_field),
		];
		for (field, val) in required {
			validate_identifier(field, val)?;
		}
		if let Some(ref norm_firm_id) = self.msg_firm_id_norm_field {
			validate_identifier("msg_firm_id_norm_field", norm_firm_id)?;
		}
		if let Some(ref norm_sender_firm) = self.msg_sender_firm_norm_field {
			validate_identifier("msg_sender_firm_norm_field", norm_sender_firm)?;
		}
		Ok(())
	}
}

/// Validates a single `ArangoDB` collection or attribute identifier.
pub fn validate_identifier(field: &'static str, ident: &str) -> Result<(), AqlError> {
	if SAFE_IDENT_RE.is_match(ident) {
		Ok(())
	} else {
		Err(AqlError::UnsafeIdentifier { field, value: ident.to_owned() })
	}
}

/// Fail-closed read-only guard rejecting any AQL write/DDL keyword
/// (`INSERT|UPDATE|REPLACE|REMOVE|UPSERT|DROP|TRUNCATE|CREATE`)
/// case-insensitively.
pub fn assert_read_only_aql(query: &str) -> Result<(), AqlError> {
	if let Some(mat) = FORBIDDEN_AQL_RE.find(query) {
		return Err(AqlError::MutationKeywordRejected { keyword: mat.as_str().to_ascii_uppercase() });
	}
	Ok(())
}

/// Parameters for building a bounded participant-window chat lookup query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticipantWindowParams {
	/// Internal salesperson identifiers (`sender_id`).
	pub salesperson_ids:      Vec<String>,
	/// External parent-group tokens (`bbg_firm_id` / `sender_firm`).
	pub external_firm_tokens: Vec<String>,
	/// Inclusive window start (`UTC`).
	pub window_start:         Timestamp,
	/// Inclusive window end (`UTC`, strictly after `window_start`, `<= 24h`).
	pub window_end:           Timestamp,
	/// Maximum candidate rooms (`1..=50`).
	pub max_rooms:            usize,
	/// Maximum returned messages (`1..=1000`).
	pub max_messages:         usize,
}

impl ParticipantWindowParams {
	/// Creates parameters with institutional defaults (`max_rooms = 25`,
	/// `max_messages = 400`).
	#[must_use]
	pub const fn new(
		salesperson_ids: Vec<String>,
		external_firm_tokens: Vec<String>,
		window_start: Timestamp,
		window_end: Timestamp,
	) -> Self {
		Self {
			salesperson_ids,
			external_firm_tokens,
			window_start,
			window_end,
			max_rooms: 25,
			max_messages: 400,
		}
	}
}

/// Parameterized read-only AQL query paired with deterministic `@bind_vars`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AqlQuery {
	/// Validated read-only AQL text using `@bind_vars` placeholders exclusively.
	pub query:     String,
	/// Deterministic bind-variable map passed separately to `ArangoDB`.
	pub bind_vars: BTreeMap<String, Value>,
}

/// Builds a strictly read-only, bounded participant-window AQL query combining
/// `RocksDB` ISO-8601 prefix bounds with `DATE_TIMESTAMP(...)` millisecond
/// bounds.
pub fn build_participant_window_query(
	params: &ParticipantWindowParams,
	schema: &ArangoSchemaConfig,
) -> Result<AqlQuery, AqlError> {
	schema.validate()?;

	let start_ms = params.window_start.as_millisecond();
	let end_ms = params.window_end.as_millisecond();
	if end_ms <= start_ms {
		return Err(AqlError::InvalidTimeWindow {
			detail: String::from("window_end must be strictly after window_start"),
		});
	}
	let span_ms = end_ms - start_ms;
	if span_ms > MAX_WINDOW_HOURS * MS_PER_HOUR {
		return Err(AqlError::WindowTooWide {
			hours:     span_ms as f64 / MS_PER_HOUR as f64,
			max_hours: MAX_WINDOW_HOURS,
		});
	}

	let clean_sp_ids: Vec<String> = params
		.salesperson_ids
		.iter()
		.map(|s| s.trim())
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
		.collect();
	if clean_sp_ids.is_empty() {
		return Err(AqlError::MissingFilter { field: "salesperson_ids" });
	}

	let clean_firm_tokens: Vec<String> = params
		.external_firm_tokens
		.iter()
		.map(|t| t.trim().to_ascii_lowercase())
		.filter(|t| !t.is_empty())
		.collect();
	if clean_firm_tokens.is_empty() {
		return Err(AqlError::MissingFilter { field: "external_firm_tokens" });
	}

	if !(1..=MAX_ROOMS).contains(&params.max_rooms) {
		return Err(AqlError::BoundExceeded {
			field: "max_rooms",
			value: params.max_rooms,
			min:   1,
			max:   MAX_ROOMS,
		});
	}
	if !(1..=MAX_MESSAGES).contains(&params.max_messages) {
		return Err(AqlError::BoundExceeded {
			field: "max_messages",
			value: params.max_messages,
			min:   1,
			max:   MAX_MESSAGES,
		});
	}

	let firm_id_pred = schema.msg_firm_id_norm_field.as_ref().map_or_else(
		|| format!("LOWER(TO_STRING(m.{})) IN @firm_tokens", schema.msg_firm_id_field),
		|norm| format!("m.{norm} IN @firm_tokens"),
	);
	let sender_firm_pred = schema.msg_sender_firm_norm_field.as_ref().map_or_else(
		|| format!("LOWER(TO_STRING(m.{})) IN @firm_tokens", schema.msg_sender_firm_field),
		|norm| format!("m.{norm} IN @firm_tokens"),
	);

	// Combine ISO-8601 prefix range bounds with DATE_TIMESTAMP millisecond
	// bounds so RocksDB index selectivity and sub-second precision are both
	// preserved.
	let time_pred = format!(
		"m.{tf} >= @start_iso AND m.{tf} <= @end_iso_hi AND DATE_TIMESTAMP(m.{tf}) >= \
		 @start_epoch_ms AND DATE_TIMESTAMP(m.{tf}) <= @end_epoch_ms",
		tf = schema.msg_time_field,
	);

	let query = format!(
		"LET sp_rooms = (\n  FOR m IN {col}\n    FILTER {time_pred}\n       AND m.{sender} IN \
		 @salesperson_ids\n    COLLECT rid = m.{room}\n    LIMIT @max_rooms_scan\n    RETURN \
		 rid\n)\nLET matched_rooms = (\n  FOR m IN {col}\n    FILTER m.{room} IN sp_rooms\n       \
		 AND {time_pred}\n       AND (\n         {firm_id_pred}\n         OR {sender_firm_pred}\n       \
		 )\n    COLLECT rid = m.{room}\n    LIMIT @max_rooms\n    RETURN rid\n)\nFOR m IN {col}\n  \
		 FILTER m.{room} IN matched_rooms\n     AND {time_pred}\n  SORT m.{room} ASC, m.{time} \
		 ASC\n  LIMIT @max_messages\n  RETURN {{\n    message_id: m.{id},\n    room_id: m.{room},\n    \
		 room_name: m.{room_name},\n    room_type: m.{room_type},\n    event_time_utc: m.{time},\n    \
		 sender_id: m.{sender},\n    sender_is_internal: m.{sender_int},\n    sender_firm: \
		 m.{sender_firm},\n    bbg_firm_id: m.{firm_id},\n    body_text: m.{text}\n  }}",
		col = schema.messages_collection,
		sender = schema.msg_sender_field,
		room = schema.msg_room_field,
		room_name = schema.msg_room_name_field,
		room_type = schema.msg_room_type_field,
		time = schema.msg_time_field,
		id = schema.msg_id_field,
		sender_int = schema.msg_sender_internal_field,
		sender_firm = schema.msg_sender_firm_field,
		firm_id = schema.msg_firm_id_field,
		text = schema.msg_text_field,
	);

	assert_read_only_aql(&query)?;

	let start_iso = params
		.window_start
		.to_zoned(TimeZone::UTC)
		.strftime("%Y-%m-%dT%H:%M:%S")
		.to_string();
	let end_iso_hi = format!(
		"{}z",
		params
			.window_end
			.to_zoned(TimeZone::UTC)
			.strftime("%Y-%m-%dT%H:%M:%S")
	);

	let mut bind_vars = BTreeMap::new();
	bind_vars.insert(String::from("start_iso"), json!(start_iso));
	bind_vars.insert(String::from("end_iso_hi"), json!(end_iso_hi));
	bind_vars.insert(String::from("start_epoch_ms"), json!(start_ms));
	bind_vars.insert(String::from("end_epoch_ms"), json!(end_ms));
	bind_vars.insert(String::from("salesperson_ids"), json!(clean_sp_ids));
	bind_vars.insert(String::from("firm_tokens"), json!(clean_firm_tokens));
	bind_vars.insert(String::from("max_rooms_scan"), json!((params.max_rooms * 4).min(200)));
	bind_vars.insert(String::from("max_rooms"), json!(params.max_rooms));
	bind_vars.insert(String::from("max_messages"), json!(params.max_messages));

	Ok(AqlQuery { query, bind_vars })
}

/// Builds a Phase-0 read-only schema-header query returning only top-level
/// attribute keys (never message text or client data).
pub fn build_header_inspection_query(collection_name: &str) -> Result<AqlQuery, AqlError> {
	validate_identifier("collection_name", collection_name)?;
	let query = format!("FOR doc IN {collection_name}\n  LIMIT 1\n  RETURN ATTRIBUTES(doc, true)");
	assert_read_only_aql(&query)?;
	Ok(AqlQuery { query, bind_vars: BTreeMap::new() })
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ts(iso: &str) -> Timestamp {
		iso.parse::<Timestamp>().expect("valid UTC timestamp")
	}

	#[test]
	fn read_only_guard_rejects_all_mutation_keywords_case_insensitively() {
		for bad in [
			"FOR m IN messages REMOVE m IN messages",
			"upsert { _key: '1' } INSERT { _key: '1' } UPDATE {} IN messages",
			"FOR m IN messages Update m WITH { body: 'x' } IN messages",
			"FOR m IN messages REPLACE m WITH {} IN messages",
			"DROP COLLECTION messages",
			"truncate messages",
			"CREATE INDEX idx ON messages",
		] {
			assert!(
				matches!(assert_read_only_aql(bad), Err(AqlError::MutationKeywordRejected { .. })),
				"expected mutation rejection for: {bad}"
			);
		}
		assert!(assert_read_only_aql("FOR m IN messages LIMIT 10 RETURN m._key").is_ok());
	}

	#[test]
	fn schema_validation_rejects_unsafe_identifiers() {
		let bad = ArangoSchemaConfig {
			messages_collection: String::from("messages; REMOVE x IN messages"),
			..ArangoSchemaConfig::default()
		};
		assert!(matches!(bad.validate(), Err(AqlError::UnsafeIdentifier { .. })));

		let bad_norm = ArangoSchemaConfig {
			msg_firm_id_norm_field: Some(String::from("123bad")),
			..ArangoSchemaConfig::default()
		};
		assert!(matches!(bad_norm.validate(), Err(AqlError::UnsafeIdentifier { .. })));
	}

	#[test]
	fn window_and_cardinality_bounds_enforced_fail_closed() {
		let schema = ArangoSchemaConfig::default();

		// > 24h rejected
		let wide = ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("90422")],
			ts("2026-12-07T08:00:00Z"),
			ts("2026-12-08T08:00:01Z"),
		);
		assert!(matches!(
			build_participant_window_query(&wide, &schema),
			Err(AqlError::WindowTooWide { .. })
		));

		// > 50 rooms rejected
		let mut too_many_rooms = ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("90422")],
			ts("2026-12-07T08:00:00Z"),
			ts("2026-12-07T10:00:00Z"),
		);
		too_many_rooms.max_rooms = 51;
		assert!(matches!(
			build_participant_window_query(&too_many_rooms, &schema),
			Err(AqlError::BoundExceeded { field: "max_rooms", .. })
		));

		// > 1000 messages rejected
		let mut too_many_msgs = ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("90422")],
			ts("2026-12-07T08:00:00Z"),
			ts("2026-12-07T10:00:00Z"),
		);
		too_many_msgs.max_messages = 1001;
		assert!(matches!(
			build_participant_window_query(&too_many_msgs, &schema),
			Err(AqlError::BoundExceeded { field: "max_messages", .. })
		));
	}

	#[test]
	fn valid_bounded_query_uses_bind_vars_and_dual_time_bounds() {
		let schema = ArangoSchemaConfig::default();
		let params = ParticipantWindowParams::new(
			vec![String::from("sp-uk-01")],
			vec![String::from("THAMES LDI"), String::from("90422")],
			ts("2026-12-07T08:00:00Z"),
			ts("2026-12-07T09:30:00Z"),
		);
		let built = build_participant_window_query(&params, &schema).expect("valid AQL");
		assert!(assert_read_only_aql(&built.query).is_ok());
		// Zero raw filter value interpolation into the query text
		assert!(!built.query.contains("sp-uk-01"));
		assert!(!built.query.contains("thames ldi"));
		assert!(!built.query.contains("90422"));
		// Dual ISO prefix + DATE_TIMESTAMP millisecond predicates present
		assert!(built.query.contains("@start_iso"));
		assert!(built.query.contains("@end_iso_hi"));
		assert!(
			built
				.query
				.contains("DATE_TIMESTAMP(m.event_time_utc) >= @start_epoch_ms")
		);
		assert!(
			built
				.query
				.contains("DATE_TIMESTAMP(m.event_time_utc) <= @end_epoch_ms")
		);
		assert_eq!(built.bind_vars["start_iso"], json!("2026-12-07T08:00:00"));
		assert_eq!(built.bind_vars["end_iso_hi"], json!("2026-12-07T09:30:00z"));
		assert_eq!(built.bind_vars["max_rooms"], json!(25));
		assert_eq!(built.bind_vars["max_messages"], json!(400));
	}

	#[test]
	fn optin_normalized_fields_and_header_inspection_query() {
		let schema = ArangoSchemaConfig {
			msg_firm_id_norm_field: Some(String::from("bbg_firm_id_norm")),
			msg_sender_firm_norm_field: Some(String::from("sender_firm_norm")),
			..ArangoSchemaConfig::default()
		};
		let params = ParticipantWindowParams::new(
			vec![String::from("sp-ca-02")],
			vec![String::from("88101")],
			ts("2026-12-07T13:00:00Z"),
			ts("2026-12-07T14:00:00Z"),
		);
		let built = build_participant_window_query(&params, &schema).expect("indexed AQL");
		assert!(built.query.contains("m.bbg_firm_id_norm IN @firm_tokens"));
		assert!(built.query.contains("m.sender_firm_norm IN @firm_tokens"));
		assert!(!built.query.contains("LOWER(TO_STRING("));

		let hdr = build_header_inspection_query("messages").expect("header query");
		assert!(hdr.query.contains("ATTRIBUTES(doc, true)"));
		assert!(hdr.bind_vars.is_empty());
		assert!(matches!(
			build_header_inspection_query("messages REMOVE"),
			Err(AqlError::UnsafeIdentifier { .. })
		));
	}
}
