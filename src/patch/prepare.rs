//! Graph validation, signal and event bindings, and working buffer allocation.

use super::*;

impl Patch {
    pub(super) fn validate(&self) -> Result<Vec<usize>, Error> {
        if self.children.is_empty() || self.outputs.is_empty() {
            return Err(Error::InvalidDefinition(
                "Patch requires children and named outputs",
            ));
        }
        for (index, child) in self.children.iter().enumerate() {
            if child.name.is_empty() || self.children[..index].iter().any(|c| c.name == child.name)
            {
                return Err(Error::InvalidDefinition("invalid or duplicate Patch child"));
            }
            match &child.node {
                Node::LFO { body, markers } => {
                    body.validate()?;
                    validate_markers(markers, false)?;
                    if body.driver != Driver::Elapsed && !markers.is_empty() {
                        return Err(Error::InvalidDefinition(
                            "Patch LFO requires elapsed position",
                        ));
                    }
                }
                Node::Envelope(body) => {
                    body.validate()?;
                    if body.initial == Initial::Current {
                        return Err(Error::InvalidDefinition(
                            "Patch Envelope needs explicit initial level",
                        ));
                    }
                }
                Node::Stages(body) => body.validate()?,
                Node::SampleHold(body) => body.validate()?,
                Node::Signal(body) => body.validate()?,
                Node::Input => {}
            }
        }
        let mut remaining = vec![0_usize; self.children.len()];
        let mut successors = vec![vec![]; self.children.len()];
        let mut encountered = vec![];
        for (index, child) in self.children.iter().enumerate() {
            if !encountered.contains(&index) {
                encountered.push(index);
            }
            if let Node::Signal(operator) = &child.node {
                for input in operator.inputs() {
                    let input = self.index(input)?;
                    if !encountered.contains(&input) {
                        encountered.push(input);
                    }
                    successors[input].push(index);
                    remaining[index] += 1;
                }
            }
        }
        // Match graphlib.TopologicalSorter: prerequisites are recorded when
        // first encountered, even before their own declaration is visited.
        let mut ready: Vec<usize> = encountered
            .into_iter()
            .filter(|i| remaining[*i] == 0)
            .collect();
        let mut order = vec![];
        while !ready.is_empty() {
            let batch = std::mem::take(&mut ready);
            for index in batch {
                order.push(index);
                for &successor in &successors[index] {
                    remaining[successor] -= 1;
                    if remaining[successor] == 0 {
                        ready.push(successor);
                    }
                }
            }
        }
        if order.len() != self.children.len() {
            return Err(Error::InvalidDefinition(
                "Patch signal dependencies contain a cycle",
            ));
        }
        let mut ranges = BTreeMap::new();
        for &index in &order {
            let child = &self.children[index];
            let range = match &child.node {
                Node::Signal(operator) => operator.range(&ranges)?,
                Node::Envelope(c) if !c.bipolar => (0.0, 1.0),
                _ => (-1.0, 1.0),
            };
            ranges.insert(child.name.clone(), range);
        }
        for (index, output) in self.outputs.iter().enumerate() {
            self.index(&output.source)?;
            if output.name.is_empty() || self.outputs[..index].iter().any(|o| o.name == output.name)
            {
                return Err(Error::InvalidDefinition(
                    "invalid or duplicate Patch output",
                ));
            }
        }
        for (index, output) in self.event_outputs.iter().enumerate() {
            self.validate_port(&output.source)?;
            if output.name.is_empty()
                || self.event_outputs[..index]
                    .iter()
                    .any(|o| o.name == output.name)
            {
                return Err(Error::InvalidDefinition(
                    "invalid or duplicate Patch event output",
                ));
            }
        }
        for connection in &self.connections {
            self.validate_port(&connection.source)?;
            if connection.every == 0
                || !connection.probability.is_finite()
                || !(0.0..=1.0).contains(&connection.probability)
                || connection.delay < Time::ZERO
            {
                return Err(Error::InvalidDefinition("invalid connection gate or delay"));
            }
            let target = &self.children[self.index(&connection.target)?].node;
            let valid = match (&connection.action, target) {
                (ConnectionAction::Capture, Node::Signal(Operator::Latch(_)))
                | (ConnectionAction::Sample, Node::SampleHold(_)) => true,
                (ConnectionAction::Start, Node::Envelope(c)) => {
                    c.start == Start::Event
                        && c.release.is_empty()
                        && c.playback == Playback::Once
                        && c.retrigger == Retrigger::Current
                }
                (ConnectionAction::Cue(cue), Node::Stages(s)) => {
                    !cue.is_empty()
                        && s.transitions
                            .iter()
                            .any(|t| t.event == format!("cue.{cue}"))
                }
                _ => false,
            };
            if !valid {
                return Err(Error::InvalidDefinition(
                    "connection action does not match its target",
                ));
            }
        }
        Ok(order)
    }

    fn validate_port(&self, port: &Port) -> Result<(), Error> {
        let node = &self.children[self.index(&port.child)?].node;
        let valid = match node {
            Node::LFO { markers, .. } => markers.iter().any(|m| m.name == port.port),
            Node::Signal(Operator::Threshold { .. }) => {
                matches!(port.port.as_str(), "rising" | "falling")
            }
            Node::Stages(s) => {
                matches!(port.port.as_str(), "done" | "stage.done")
                    || s.stages.iter().any(|stage| {
                        let (markers, playback) = match &stage.body {
                            Body::Envelope(c) => (&c.markers, c.playback),
                            _ => (&stage.markers, Playback::Once),
                        };
                        markers.iter().any(|m| m.name == port.port)
                            || playback != Playback::Once
                                && (port.port == "cycle"
                                    || playback == Playback::PingPong && port.port == "turned")
                    })
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(Error::InvalidDefinition("unknown Patch child event port"))
        }
    }
}

impl BoundPatch {
    pub(super) fn new(patch: &Patch) -> Result<Self, Error> {
        let mut inputs = Vec::with_capacity(patch.children.len());
        let mut routes = vec![BTreeMap::<String, Routes>::new(); patch.children.len()];
        for child in &patch.children {
            inputs.push(match &child.node {
                Node::Signal(op) => op
                    .inputs()
                    .iter()
                    .map(|name| patch.index(name))
                    .collect::<Result<_, _>>()?,
                _ => Vec::new(),
            });
        }
        for (order, connection) in patch.connections.iter().enumerate() {
            let source = &connection.source;
            routes[patch.index(&source.child)?]
                .entry(source.port.clone())
                .or_default()
                .connections
                .push((order, patch.index(&connection.target)?));
        }
        for (index, output) in patch.event_outputs.iter().enumerate() {
            let source = &output.source;
            routes[patch.index(&source.child)?]
                .entry(source.port.clone())
                .or_default()
                .exports
                .push(index);
        }
        let outputs = patch
            .outputs
            .iter()
            .map(|o| patch.index(&o.source))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            body: patch.clone(),
            inputs,
            routes,
            outputs,
        })
    }
}

impl Scratch {
    pub(super) fn new(
        patch: &Patch,
        state: &mut PatchState,
        pending_limit: Option<usize>,
    ) -> Result<Self, Error> {
        let bindings = Arc::clone(state.check_definition(patch)?);
        let mut envelopes = Vec::with_capacity(patch.children.len());
        for (child, current) in patch.children.iter().zip(&mut state.children) {
            envelopes.push(match (&child.node, current) {
                (Node::Envelope(body), Some(ChildState::Envelope(current))) => {
                    let commands = body.prepare_commands(current)?;
                    let mut initial = body.initial(Time::ZERO)?;
                    initial.definition.clone_from(&current.definition);
                    // Reuse the prepared command capacity for a fresh voice too.
                    drop(body.prepare_commands(&mut initial)?);
                    Some(PreparedEnvelope { initial, commands })
                }
                _ => None,
            });
        }
        let mut names: Vec<String> = ["done", "stage.done", "cycle", "turned"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        for child in &patch.children {
            names.push(child.name.clone());
            match &child.node {
                Node::LFO { markers, .. } => names.extend(markers.iter().map(|m| m.name.clone())),
                Node::Stages(body) => {
                    for stage in &body.stages {
                        names.push(stage.name.clone());
                        let markers = match &stage.body {
                            Body::Envelope(e) => &e.markers,
                            Body::LFO(_) => &stage.markers,
                        };
                        names.extend(markers.iter().map(|m| m.name.clone()));
                    }
                }
                _ => {}
            }
        }
        names.extend(patch.event_outputs.iter().map(|o| o.name.clone()));
        names.sort();
        names.dedup();
        let markers = patch
            .children
            .iter()
            .map(|c| match &c.node {
                Node::LFO { markers, .. } => markers.len(),
                _ => 0,
            })
            .sum();
        let keys = patch
            .connections
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if matches!(c.probability, 0.0 | 1.0) {
                    return 0;
                }
                let command = match &c.action {
                    ConnectionAction::Capture => format!("capture-{}-{i}", c.target),
                    ConnectionAction::Cue(_) => format!("cue-{i}"),
                    _ => format!("start-{i}"),
                };
                let target = if c.action == ConnectionAction::Capture {
                    state.name.clone()
                } else {
                    format!("patch-{}-{}", state.name, c.target)
                };
                stream_key(0, &format!("{target}:{command}"))
            })
            .collect();
        Ok(Self {
            processed: 0,
            bindings,
            envelopes,
            sample_keys: patch
                .children
                .iter()
                .map(|c| {
                    if matches!(c.node, Node::SampleHold(_)) {
                        stream_key(0, &format!("patch-{}-{}:sample-hold", state.name, c.name))
                    } else {
                        0
                    }
                })
                .collect(),
            pending_limit,
            signals: vec![None; patch.children.len()],
            edges: Vec::with_capacity(patch.children.len()),
            names: names.into(),
            stages: Vec::with_capacity(
                if patch
                    .children
                    .iter()
                    .any(|c| matches!(c.node, Node::Stages(_)))
                {
                    4096
                } else {
                    0
                },
            ),
            lfos: Vec::with_capacity(markers),
            due: Vec::with_capacity(if patch.connections.is_empty() {
                0
            } else {
                pending_limit.unwrap_or(4096)
            }),
            actions: patch
                .connections
                .iter()
                .map(|c| Arc::new(c.action.clone()))
                .collect(),
            keys,
        })
    }
}
