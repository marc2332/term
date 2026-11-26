marcterm.action {
    name = "visits",
    title = "Count Example Visits",
    run = function()
        local visits = (marcterm.storage:get("visits") or 0) + 1
        marcterm.storage:set("visits", visits)
        return { visits = visits }
    end,
}
