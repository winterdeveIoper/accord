let heard = 0, name = "nobody", open = false;
function draw() {
    if (!open) return;
    yapfast.call("ui.open_dialog", { tree: { rows: [
        { cells: [{ kind: "title", text: `Heard ${heard} for ${name}` }] },
        { cells: [{ kind: "input", id: "name", text: "Name", value: name }] },
        { cells: [{ kind: "button", id: "done", text: "Done" }] }
    ] } });
}
yapfast.register({
    command() {
        open = true;
        draw();
        return { value: null };
    },
    event({ events }) {
        heard += events.filter((event) => event.kind === "message_create").length;
        draw();
    },
    input({ kind, action, id, value }) {
        if (kind === "menu") {
            const { ok: loud } = yapfast.call("settings.get", { key: "loud" });
            yapfast.call("ui.toast", { text: loud ? "MEASURED" : "measured" });
        } else if (id === "name") {
            name = value;
            draw();
        } else if (id === "done") {
            open = false;
            yapfast.call("ui.clear_slot", { slot: "dialog" });
        }
    },
    decorate({ body }) {
        return { tree: { rows: [{ cells: [{ kind: "text", text: `${body.length} letters` }] }] } };
    }
});
