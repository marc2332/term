local storage = marcterm.storage

local function is_gitui(process)
    return process and (
        process.name == "gitui"
        or (process.executable and process.executable:match("([^/]+)$") == "gitui")
    )
end

marcterm.on("terminal.process_changed", function(ctx)
    local key = "panels/" .. ctx.panel_key
    if is_gitui(ctx.process) then
        local executable = ctx.process.executable
        if not executable or executable:match("([^/]+)$") ~= "gitui" then
            executable = "gitui"
        end

        storage:set(key, {
            version = 1,
            kind = "gitui",
            command = { executable },
            cwd = ctx.process.cwd,
        })
    elseif is_gitui(ctx.previous_process) then
        local saved = storage:get(key)
        if saved and not saved.locator then
            storage:delete(key)
        end
    end
end)

marcterm.on_message(function(ctx, payload)
    local key = "panels/" .. ctx.panel_key
    if payload.type == "pi.closed" then
        storage:delete(key)
        return { saved = false }
    end

    if payload.type ~= "pi.session"
        or payload.locator_format ~= "file"
        or type(payload.locator) ~= "string"
        or payload.locator == ""
        or #payload.locator > 4096
        or type(payload.cwd) ~= "string"
        or payload.cwd == ""
    then
        error("Invalid Pi session report")
    end

    storage:set(key, {
        version = 1,
        kind = "pi",
        locator = payload.locator,
        command = { "pi", "--session", payload.locator },
        cwd = payload.cwd,
    })
    return { saved = true }
end)

marcterm.hook("terminal.creating", function(ctx)
    if not ctx.panel_key then return end

    local saved = storage:get("panels/" .. ctx.panel_key)
    if saved then
        ctx.command = saved.command
        ctx.cwd = saved.cwd
    end
end)

local function clear(ctx)
    storage:delete("panels/" .. ctx.panel_key)
end

marcterm.on("terminal.exited", clear)
marcterm.on("panel.closed", clear)
