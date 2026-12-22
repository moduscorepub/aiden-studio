//! Subagent relays: subagent state updates and relayed session messages.

use super::*;

impl Transcript {
	/// A `subagent_update` seen on session `owner` (`None`: the open
	/// session; the update's `sessionId` is the child). The first one for a
	/// child announces its card as [`Transcript::subagent`]'s spawn does
	/// (title → name, description → task), so a child the private
	/// `subagent_spawned` announced too stays one card. Every one patches
	/// it: an omitted field keeps its value, `null` clears it (the name, the
	/// task, the cancel capability); a state sets the card's: `running` →
	/// running, `requires_action` → running with a `needs input` note,
	/// `idle` → done (cancelled for a `cancelled` stop reason, failed for a
	/// `refusal`); `unknown`, custom states and `null` keep it. An idle child
	/// stays open: it can be messaged and run again, and its updates keep
	/// landing under its card.
	pub(super) fn subagent_update(
		&mut self,
		owner: Option<&str>,
		update: acp::SubagentUpdate,
		now: u64,
	) {
		let id = update.session_id.0.to_string();
		let title = update
			.title
			.as_opt_ref()
			.map(|t| t.cloned().unwrap_or_default());
		let description = update
			.description
			.as_opt_ref()
			.map(|d| d.cloned().unwrap_or_default());
		if !self.agents.iter().any(|agent| agent.id == id) {
			let spawned = Subagent::Spawned {
				id:     id.clone(),
				name:   title.clone().unwrap_or_default(),
				task:   description.clone().unwrap_or_default(),
				prompt: None,
			};
			self.subagent(owner, spawned, now);
		}
		let Some(index) = self.agents.iter().rposition(|agent| agent.id == id) else {
			return;
		};
		if let Some(title) = &title
			&& self.agents[index].name != *title
		{
			self.agents[index].alias = self.alias(title, &self.agents[index].call);
			self.agents[index].name.clone_from(title);
		}
		let agent = &mut self.agents[index];
		if let Some(description) = &description {
			agent.task.clone_from(description);
		}
		if let Some(capabilities) = update.capabilities.as_opt_ref() {
			agent.cancellable = capabilities.is_some_and(|c| c.cancel.is_some());
		}
		let state = update
			.state
			.as_opt_ref()
			.flatten()
			.and_then(subagent_status);
		if state.is_some_and(|(status, _)| !status.settled()) {
			// Running again after the private path settled it: its updates
			// land again.
			agent.state = None;
		}
		let prompt = description.filter(|_| !agent.prompted);
		let call = agent.call.clone();
		self.with_tool(&call, |tool| {
			if let Some(title) = title {
				set_input(tool, "name", &title);
				tool.title = title;
			}
			if let Some(prompt) = prompt {
				set_input(tool, "prompt", &prompt);
			}
			if let Some((status, note)) = state {
				tool.status = status;
				tool.note = note;
				tool.took = status.settled().then(|| now.saturating_sub(tool.started));
			}
			tool.resolve();
		});
		if let Some((status, _)) = state
			&& status.settled()
		{
			self.end_child_calls(&call, status, now);
		}
	}

	/// A `session_message` seen on session `envelope` (`None`: the open
	/// session): an upsert of its message's text (omitted content keeps it,
	/// `null` or `[]` clears it). See [`Transcript::relay`].
	pub(super) fn session_message(&mut self, envelope: Option<&str>, message: acp::SessionMessage) {
		let text = match message.content.as_opt_ref() {
			None => RelayText::Keep,
			Some(blocks) => RelayText::Replace(blocks.map_or_default(|b| message_text(b.as_slice()))),
		};
		let id = message.message_id.0.to_string();
		let (sender, recipient) =
			(message.sender_session_id.value(), message.recipient_session_id.value());
		self.relay(envelope, id, sender, recipient, text);
	}

	/// A `session_message_chunk` seen on session `envelope` (`None`: the
	/// open session): appends to its message's text. A chunk names no
	/// participants, so one that comes before the `session_message` placing
	/// its message is held until that arrives. See [`Transcript::relay`].
	pub(super) fn session_message_chunk(
		&mut self,
		envelope: Option<&str>,
		chunk: acp::SessionMessageChunk,
	) {
		let text = message_text(std::slice::from_ref(&chunk.content));
		if text.is_empty() {
			return;
		}
		let key = (envelope.unwrap_or_default().to_owned(), chunk.message_id.0.to_string());
		if !self.relays.contains_key(&key) {
			self.unplaced.entry(key).or_default().push_str(&text);
			return;
		}
		self.relay(envelope, key.1, None, None, RelayText::Append(text));
	}

	/// Lands message `message` seen on session `envelope` on a subagent's
	/// card. Sent to a known subagent (the recipient), it is that
	/// subagent's prompt (it replaces the description as the card's
	/// assignment); sent by one (the sender), it is what it said (added to
	/// the card's output, unless the subagent's own stream already carried
	/// that text). Seen on a subagent's own session without either naming a
	/// known subagent, it is that subagent's: received unless it sent it.
	/// The first `session_message` places it, starting from the text its
	/// chunks streamed before; later updates land where it did (the ids may
	/// be omitted then). A message of no known subagent is dropped.
	pub(super) fn relay(
		&mut self,
		envelope: Option<&str>,
		message: String,
		sender: Option<&acp::SessionId>,
		recipient: Option<&acp::SessionId>,
		text: RelayText,
	) {
		let key = (envelope.unwrap_or_default().to_owned(), message);
		let fresh = !self.relays.contains_key(&key);
		if fresh {
			let known = |id: &str| {
				self
					.agents
					.iter()
					.rev()
					.find(|agent| agent.id == id)
					.map(|agent| agent.call.clone())
			};
			let sender = sender.map(|s| &*s.0);
			let recipient = recipient.map(|r| &*r.0);
			// A grandchild's handback names two known sessions: it is
			// the sender's report, not a new assignment for its owner.
			let from = sender.and_then(known);
			let to = recipient.and_then(known);
			let handback = from.as_ref().is_some_and(|call| {
				self
					.tool(call)
					.is_some_and(|tool| tool.parent.is_some() && tool.parent == to)
			});
			let found = to
				.filter(|_| !handback)
				.map(|call| (call, true))
				.or_else(|| from.map(|call| (call, false)))
				.or_else(|| envelope.and_then(|e| known(e).map(|call| (call, sender != Some(e)))));
			let held = self.unplaced.remove(&key).unwrap_or_default();
			let Some((call, to_child)) = found else {
				tracing::debug!(id = key.1.as_str(), "message of no known subagent; dropped");
				return;
			};
			self
				.relays
				.insert(key.clone(), Relay { call, to_child, text: held });
		}
		let Some(relay) = self.relays.get_mut(&key) else {
			return;
		};
		// A fresh card shows none of the held text yet.
		let old = if fresh {
			String::new()
		} else {
			relay.text.clone()
		};
		if matches!(text, RelayText::Keep) && relay.text == old {
			return;
		}
		text.apply(&mut relay.text);
		let call = relay.call.clone();
		let new = relay.text.clone();
		// The two linked views of a launch/handback can have different
		// message ids. Index the payload once, not once per envelope.
		let first_text = old.is_empty() && !new.is_empty();
		let added = if relay.to_child {
			let prompted = self
				.agents
				.iter_mut()
				.find(|agent| agent.call == call)
				.is_some_and(|agent| std::mem::replace(&mut agent.prompted, true));
			self.with_tool(&call, |tool| {
				let same = prompted
					&& tool
						.raw_input
						.as_ref()
						.and_then(|i| i.get("prompt"))
						.and_then(Value::as_str)
						== Some(&new);
				set_input(tool, "prompt", &new);
				!same
			})
		} else {
			self.with_tool(&call, |tool| {
				let before = tool.said.len();
				relay_said(&mut tool.said, &old, &new);
				tool.said.len() > before
			})
		};
		if first_text
			&& added == Some(true)
			&& let Some(stream) = self.stream_mut(&call)
		{
			stream.relay(key);
		}
	}
}
