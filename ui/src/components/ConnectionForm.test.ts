import { beforeEach, expect, test, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";

vi.mock("../lib/api", () => ({
  api: {
    libraryGet: vi.fn(),
    startupWarnings: vi.fn(),
    connectionSave: vi.fn(),
  },
}));

import type { Connection } from "../lib/bindings/Connection";
import { api } from "../lib/api";
import { library } from "../lib/stores/library.svelte";
import ConnectionForm from "./ConnectionForm.svelte";

function setup() {
  const props = { onsaved: vi.fn(), oncancel: vi.fn() };
  render(ConnectionForm, props);
  return props;
}

const type = (label: string, value: string) =>
  fireEvent.input(screen.getByLabelText(label), { target: { value } });
const save = () =>
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

beforeEach(() => {
  vi.resetAllMocks();
  library.groups = [];
  library.connections = [];
  vi.mocked(api.libraryGet).mockResolvedValue({
    version: 1,
    groups: [],
    connections: [],
  });
  vi.mocked(api.startupWarnings).mockResolvedValue([]);
  vi.mocked(api.connectionSave).mockResolvedValue([]);
});

test("form inputs have accessible labels", () => {
  setup();
  expect(screen.getByLabelText("Host")).toBeTruthy();
  expect(screen.getByLabelText("Port")).toBeTruthy();
  expect(screen.getByLabelText("Username")).toBeTruthy();
});

test("form shows inline error for empty host and does not call connectionSave", async () => {
  setup();
  await type("Name", "web");
  await type("Username", "luca");
  await save();
  const host = screen.getByLabelText("Host");
  expect(host.getAttribute("aria-invalid")).toBe("true");
  const msg = document.getElementById(host.getAttribute("aria-describedby")!);
  expect(msg?.textContent).toMatch(/required|empty/i);
  expect(api.connectionSave).not.toHaveBeenCalled();
});

test("server-side config.invalid error lands under field", async () => {
  vi.mocked(api.connectionSave).mockRejectedValue({
    code: "config.invalid",
    params: { field: "host", reason: "bad host" },
  });
  const { onsaved } = setup();
  await type("Name", "web");
  await type("Host", "example.com");
  await type("Username", "luca");
  await save();
  const host = screen.getByLabelText("Host");
  await waitFor(() => expect(host.getAttribute("aria-invalid")).toBe("true"));
  const msg = document.getElementById(host.getAttribute("aria-describedby")!);
  expect(msg?.textContent).toContain("bad host");
  expect(onsaved).not.toHaveBeenCalled();
});

test("saves a trimmed connection and never sends an empty secret", async () => {
  const { onsaved } = setup();
  await type("Name", " web ");
  await type("Host", "example.com");
  await type("Username", "luca");
  await save();
  await waitFor(() => expect(onsaved).toHaveBeenCalled());
  const [c, password, passphrase] = vi.mocked(api.connectionSave).mock.calls[0];
  expect(c).toMatchObject({
    name: "web",
    host: "example.com",
    port: 22,
    auth: { type: "Password", save: false },
  });
  expect(password).toBeNull();
  expect(passphrase).toBeNull();
});

test("local forward needs an IP bind address", async () => {
  setup();
  await type("Name", "web");
  await type("Host", "example.com");
  await type("Username", "luca");
  await fireEvent.click(
    screen.getByRole("button", { name: "Add local forward" }),
  );
  await type("Bind address", "localhost");
  await save();
  expect(
    screen.getByLabelText("Bind address").getAttribute("aria-invalid"),
  ).toBe("true");
  expect(api.connectionSave).not.toHaveBeenCalled();
});

const secrets = () => {
  const [, password, passphrase] = vi.mocked(api.connectionSave).mock.calls[0];
  return { password, passphrase };
};

async function fillBasics() {
  await type("Name", "web");
  await type("Host", "example.com");
  await type("Username", "luca");
}

test("password saved but left empty is sent as null", async () => {
  setup();
  await fillBasics();
  await fireEvent.click(screen.getByLabelText("Save password in the keychain"));
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(secrets()).toEqual({ password: null, passphrase: null });
});

test("a typed password is passed through", async () => {
  setup();
  await fillBasics();
  await fireEvent.click(screen.getByLabelText("Save password in the keychain"));
  await type("Password", "s3cret");
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(secrets()).toEqual({ password: "s3cret", passphrase: null });
});

test("key passphrase: empty is null, typed is passed through", async () => {
  setup();
  await fillBasics();
  await fireEvent.change(screen.getByLabelText("Method"), {
    target: { value: "Key" },
  });
  await fireEvent.click(
    screen.getByLabelText("Save passphrase in the keychain"),
  );
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalledTimes(1));
  expect(secrets()).toEqual({ password: null, passphrase: null });

  await type("Passphrase", "hunter2");
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalledTimes(2));
  expect(vi.mocked(api.connectionSave).mock.calls[1].slice(1)).toEqual([
    null,
    "hunter2",
  ]);
});

const radio = (name: string) => screen.getByRole("radio", { name });

test("chosen icon and color are saved", async () => {
  setup();
  await fillBasics();
  await fireEvent.click(radio("Database"));
  await fireEvent.click(radio("Red"));
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(vi.mocked(api.connectionSave).mock.calls[0][0]).toMatchObject({
    icon: "database",
    color: "red",
  });
});

test("From group saves no color", async () => {
  setup();
  await fillBasics();
  await fireEvent.click(radio("Red"));
  await fireEvent.click(radio("From group"));
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  const [c] = vi.mocked(api.connectionSave).mock.calls[0];
  expect(c.color).toBeUndefined();
  expect(c.icon).toBeUndefined();
});

test("avatar preview follows the choices", async () => {
  library.groups = [{ id: "g", name: "Servers", color: "teal" }];
  const { container } = render(ConnectionForm, {
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
  await type("Name", "prod-db");
  const avatar = () => container.querySelector(".avatar")!;
  expect(avatar().textContent?.trim()).toBe("PD");
  expect(avatar().classList.contains("tag-none")).toBe(true);
  await fireEvent.change(screen.getByLabelText("Group"), {
    target: { value: "g" },
  });
  expect(avatar().classList.contains("tag-teal")).toBe(true);
  await fireEvent.click(radio("Red"));
  expect(avatar().classList.contains("tag-red")).toBe(true);
  await fireEvent.click(radio("Server"));
  expect(avatar().querySelector("svg")).not.toBeNull();
});

test("the Automatic method saves an Auto connection", async () => {
  setup();
  await fillBasics();
  await fireEvent.change(screen.getByLabelText("Method"), {
    target: { value: "Auto" },
  });
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  const [c] = vi.mocked(api.connectionSave).mock.calls[0];
  expect(c.auth).toEqual({ type: "Auto" });
  expect(screen.getByRole("option", { name: "Automatic" })).toBeTruthy();
});

test("a pre-filled new connection (quick tab) is created and handed to onsaved", async () => {
  vi.mocked(api.connectionSave).mockResolvedValue([]);
  vi.mocked(api.libraryGet).mockResolvedValue({
    version: 1,
    groups: [],
    connections: [],
  });
  vi.mocked(api.startupWarnings).mockResolvedValue([]);
  const onsaved = vi.fn();
  const quick = {
    id: "q",
    name: "example.com",
    host: "example.com",
    port: 22,
    username: "luca",
    auth: { type: "Auto" },
    group_id: null,
    jump_via: null,
    forwards: [],
  } satisfies Connection;
  render(ConnectionForm, {
    connection: quick,
    isNew: true,
    onsaved,
    oncancel: vi.fn(),
  });
  expect(screen.getByRole("heading").textContent).toBe("New connection");
  await save();
  await waitFor(() => expect(onsaved).toHaveBeenCalled());
  expect(onsaved.mock.calls[0][0]).toMatchObject({
    id: "q",
    name: "example.com",
    auth: { type: "Auto" },
  });
});

test("notes are saved; blank notes leave the key out", async () => {
  setup();
  await fillBasics();
  await type("Notes", "Rack 3");
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalledTimes(1));
  expect(vi.mocked(api.connectionSave).mock.calls[0][0].notes).toBe("Rack 3");

  await type("Notes", "  \n ");
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalledTimes(2));
  expect(vi.mocked(api.connectionSave).mock.calls[1][0]).not.toHaveProperty(
    "notes",
  );
});

test("notes of exactly 4096 bytes are saved", async () => {
  setup();
  await fillBasics();
  await type("Notes", "è".repeat(2048));
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalledTimes(1));
});

test("notes over 4096 bytes are refused under the field", async () => {
  setup();
  await fillBasics();
  // 4097 bytes: 2048 two-byte characters plus one more byte.
  await type("Notes", "è".repeat(2048) + "x");
  await save();
  const field = screen.getByLabelText("Notes");
  expect(field.getAttribute("aria-invalid")).toBe("true");
  expect(
    document.getElementById(field.getAttribute("aria-describedby")!)
      ?.textContent,
  ).toBe("Notes too long (at most 4 KB).");
  expect(api.connectionSave).not.toHaveBeenCalled();
});

test("a server-side notes error lands under the field", async () => {
  vi.mocked(api.connectionSave).mockRejectedValue({
    code: "config.invalid",
    params: { field: "notes", reason: "too long" },
  });
  setup();
  await fillBasics();
  await type("Notes", "x");
  await save();
  const field = screen.getByLabelText("Notes");
  await waitFor(() => expect(field.getAttribute("aria-invalid")).toBe("true"));
  expect(
    document.getElementById(field.getAttribute("aria-describedby")!)
      ?.textContent,
  ).toContain("too long");
});

test("+ SOCKS adds a row with defaults and saves a Dynamic rule", async () => {
  setup();
  await fillBasics();
  await fireEvent.click(screen.getByRole("button", { name: "+ SOCKS" }));
  expect(
    (screen.getByLabelText("Bind address") as HTMLInputElement).value,
  ).toBe("127.0.0.1");
  expect((screen.getByLabelText("Bind port") as HTMLInputElement).value).toBe(
    "1080",
  );
  expect(screen.queryByLabelText("Destination host")).toBeNull();
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(vi.mocked(api.connectionSave).mock.calls[0][0].forwards).toEqual([
    {
      type: "Dynamic",
      bind_host: "127.0.0.1",
      bind_port: 1080,
      auto_start: false,
    },
  ]);
});

test("a saved Dynamic rule opens as a SOCKS row without destination fields", () => {
  render(ConnectionForm, {
    connection: {
      id: "c",
      name: "w",
      host: "h",
      port: 22,
      username: "u",
      auth: { type: "Auto" },
      group_id: null,
      jump_via: null,
      forwards: [
        {
          type: "Dynamic",
          bind_host: "127.0.0.1",
          bind_port: 1081,
          auto_start: true,
        },
      ],
    } satisfies Connection,
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
  expect(screen.getByText("SOCKS 1: 127.0.0.1:1081")).toBeTruthy();
  expect(screen.getByLabelText("Bind address")).toBeTruthy();
  expect(screen.queryByLabelText("Destination port")).toBeNull();
});

test("saving keeps the auth and forwards this version does not know", async () => {
  const connection: Connection = {
    id: "c",
    name: "n",
    group_id: null,
    host: "h",
    port: 22,
    username: "u",
    auth: { type: "Unknown" },
    jump_via: null,
    forwards: [{ type: "Unknown" }],
  };
  render(ConnectionForm, { connection, onsaved: vi.fn(), oncancel: vi.fn() });
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  const [c] = vi.mocked(api.connectionSave).mock.calls[0];
  expect(c.auth).toEqual({ type: "Unknown" });
  expect(c.forwards).toEqual([{ type: "Unknown" }]);
});

const saved = (id: string, extra: Partial<Connection> = {}): Connection => ({
  id,
  name: id,
  group_id: null,
  host: "example.com",
  port: 22,
  username: "luca",
  auth: { type: "Agent" },
  jump_via: null,
  forwards: [],
  ...extra,
});

const jumpOptions = () =>
  [...(screen.getByLabelText("Connect through") as HTMLSelectElement).options]
    .map((o) => o.value)
    .filter(Boolean);

test("a connection that needs a newer version is not offered as jump host", () => {
  library.connections = [
    saved("old"),
    saved("newer", { auth: { type: "Unknown" } }),
  ];
  setup();
  expect(jumpOptions()).toEqual(["old"]);
});

test("a jump host already set is kept even if it needs a newer version", async () => {
  library.connections = [saved("newer", { auth: { type: "Unknown" } })];
  render(ConnectionForm, {
    connection: saved("web", { jump_via: "newer" }),
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
  expect(jumpOptions()).toEqual(["newer"]);
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(vi.mocked(api.connectionSave).mock.calls[0][0].jump_via).toBe("newer");
});

test("an unknown forward cannot be edited or removed and keeps its place", async () => {
  const local = {
    type: "Local",
    bind_host: "127.0.0.1",
    bind_port: 5432,
    dest_host: "db",
    dest_port: 5432,
    auto_start: false,
  } as const;
  render(ConnectionForm, {
    connection: saved("web", { forwards: [{ type: "Unknown" }, local] }),
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
  expect(screen.getByText("Requires a newer version of Pylentra")).toBeTruthy();
  // Only the known rule has fields and a Remove button.
  expect(screen.getAllByLabelText("Bind port")).toHaveLength(1);
  expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1);
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  expect(vi.mocked(api.connectionSave).mock.calls[0][0].forwards).toEqual([
    { type: "Unknown" },
    local,
  ]);
});

const unknown = { type: "Unknown" } as const;
const known = {
  type: "Local",
  bind_host: "127.0.0.1",
  bind_port: 5432,
  dest_host: "db",
  dest_port: 5432,
  auto_start: false,
} as const;

const editBetweenUnknown = () =>
  render(ConnectionForm, {
    connection: saved("web", { forwards: [unknown, known, unknown] }),
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
const savedForwards = async () => {
  await save();
  await waitFor(() => expect(api.connectionSave).toHaveBeenCalled());
  return vi.mocked(api.connectionSave).mock.calls[0][0].forwards;
};

test("unknown forwards are numbered by position, like the others", () => {
  editBetweenUnknown();
  for (const name of ["Port forward 1", "Local forward 2", "Port forward 3"])
    expect(screen.getByRole("group", { name })).toBeTruthy();
});

test("removing the known forward keeps both unknown ones", async () => {
  editBetweenUnknown();
  await fireEvent.click(screen.getByRole("button", { name: "Remove" }));
  expect(await savedForwards()).toEqual([unknown, unknown]);
});

test("an added forward goes after the unknown ones", async () => {
  editBetweenUnknown();
  await fireEvent.click(screen.getByRole("button", { name: "+ SOCKS" }));
  expect(await savedForwards()).toEqual([
    unknown,
    known,
    unknown,
    {
      type: "Dynamic",
      bind_host: "127.0.0.1",
      bind_port: 1080,
      auto_start: false,
    },
  ]);
});

test("a kept jump host that needs a newer version says so", () => {
  library.connections = [saved("newer", { auth: { type: "Unknown" } })];
  render(ConnectionForm, {
    connection: saved("web", { jump_via: "newer" }),
    onsaved: vi.fn(),
    oncancel: vi.fn(),
  });
  expect(
    screen.getByRole("option", {
      name: "newer (Requires a newer version of Pylentra)",
    }),
  ).toBeTruthy();
});
