(() => {
    const $ = (selector, root = document) => root.querySelector(selector);
    const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
    const narrow = () => matchMedia("(max-width: 860px)").matches;
    const PIN_KEY = "portal.rail.pinned";

    const shell = $("#shell");
    const rail = $("#rail");
    const pin = $("#pin");
    const scrim = $("#scrim");
    const modal = $("#modal");
    const modalBody = $("#modal-body");
    const snack = $("#snack");

    let pinned = false;
    let leaveTimer = 0;
    let snackTimer = 0;

    const readPin = () => {
        try {
            return localStorage.getItem(PIN_KEY) === "1";
        } catch {
            return false;
        }
    };

    const writePin = (value) => {
        try {
            localStorage.setItem(PIN_KEY, value ? "1" : "0");
        } catch {
            return;
        }
    };

    const openRail = () => {
        clearTimeout(leaveTimer);
        rail.classList.add("open");
    };

    const closeRail = () => {
        if (pinned) return;
        clearTimeout(leaveTimer);
        leaveTimer = setTimeout(() => rail.classList.remove("open"), 180);
    };

    const setPinned = (value) => {
        pinned = value;
        shell.classList.toggle("pinned", value);
        pin.setAttribute("aria-pressed", String(value));
        pin.setAttribute("aria-label", value ? "Soltar menú" : "Fijar menú abierto");
        if (value) openRail();
        else closeRail();
    };

    const setDrawer = (open) => {
        rail.classList.toggle("open", open);
        scrim.hidden = !open;
        $("#menu-toggle").setAttribute("aria-label", open ? "Cerrar menú" : "Abrir menú");
    };

    if (shell && rail) {
        document.addEventListener("pointermove", (event) => {
            if (narrow() || pinned) return;
            const edge = (rail.classList.contains("open") ? 248 : 76) + 28;
            if (event.clientX <= edge) openRail();
            else closeRail();
        });
        document.documentElement.addEventListener("pointerleave", () => {
            if (!narrow()) closeRail();
        });
        rail.addEventListener("focusin", () => {
            if (!narrow()) openRail();
        });
        rail.addEventListener("focusout", (event) => {
            if (!narrow() && !rail.contains(event.relatedTarget)) closeRail();
        });
        pin.addEventListener("click", () => {
            setPinned(!pinned);
            writePin(pinned);
        });
        $("#menu-toggle").addEventListener("click", () => setDrawer(!rail.classList.contains("open")));
        scrim.addEventListener("click", () => setDrawer(false));
        if (!narrow() && readPin()) {
            shell.classList.add("instant");
            setPinned(true);
            requestAnimationFrame(() => requestAnimationFrame(() => shell.classList.remove("instant")));
        }
    }

    document.addEventListener("pointerdown", (event) => {
        const target = event.target.closest(".btn, .icon, .fab, .fchip, .seg label, .rail nav a, .rail .link, .day");
        if (!target || target.disabled || target.classList.contains("off")) return;
        const rect = target.getBoundingClientRect();
        const size = Math.max(rect.width, rect.height) * 2.2;
        const wave = document.createElement("span");
        wave.className = "ripple";
        wave.style.setProperty("width", `${size}px`);
        wave.style.setProperty("height", `${size}px`);
        wave.style.setProperty("left", `${event.clientX - rect.left - size / 2}px`);
        wave.style.setProperty("top", `${event.clientY - rect.top - size / 2}px`);
        target.append(wave);
        wave.addEventListener("animationend", () => wave.remove());
    });

    const toast = (text) => {
        snack.textContent = text;
        snack.classList.add("on");
        clearTimeout(snackTimer);
        snackTimer = setTimeout(() => snack.classList.remove("on"), 3400);
    };

    const openDialog = (url) => htmx.ajax("GET", url, { target: "#modal-body", swap: "innerHTML" });

    const refresh = () => {
        const zone = $("#zone");
        if (!zone) {
            location.reload();
            return;
        }
        const url = new URL(location.href);
        const day = $("#selected-day");
        if (day) url.searchParams.set("day", day.value);
        htmx.ajax("GET", url.pathname + url.search, { target: "#zone", select: "#zone", swap: "outerHTML" });
    };

    const syncDay = () => {
        const selected = $("#selected-day");
        if (!selected) return;
        $$(".day[data-date]").forEach((button) =>
            button.setAttribute("aria-pressed", String(button.dataset.date === selected.value)),
        );
    };

    const toMinutes = (value) => {
        const [hours, minutes] = value.split(":").map(Number);
        return Number.isNaN(hours) || Number.isNaN(minutes) ? null : hours * 60 + minutes;
    };

    const formatHours = (hours) => `${+hours.toFixed(2)}`.replace(".", ",");

    const syncAbsence = (form) => {
        const select = $("[data-type-select]", form);
        const toggle = $(".byh", form);
        const note = $(".hours-note", form);
        const start = $('[name="start_time"]', form);
        const end = $('[name="end_time"]', form);
        const measure = select?.selectedOptions[0]?.dataset.measure ?? "both";
        form.dataset.measure = measure;
        if (toggle) {
            if (measure === "hours") toggle.checked = true;
            if (measure === "days") toggle.checked = false;
            toggle.disabled = measure === "hours" || measure === "days";
        }
        if (!note || !start || !end) return;
        const from = toMinutes(start.value);
        const to = toMinutes(end.value);
        if (from === null || to === null || to <= from) {
            note.textContent = "Indica la hora de inicio y una hora de fin posterior";
            return;
        }
        const hours = (to - from) / 60;
        note.textContent = `${formatHours(hours)} ${hours === 1 ? "hora" : "horas"} de una jornada de 8`;
    };

    const syncDates = (form, changed) => {
        const from = $('[name="start_date"]', form);
        const to = $('[name="end_date"]', form);
        const half = $('[name="duration"][value="half"]', form)?.checked;
        if (from && to && (half || (changed === from && (!to.value || to.value < from.value)))) to.value = from.value;
    };

    const prepare = (root) => {
        $$("[data-absence]", root).forEach(syncAbsence);
        const invalid = $('[aria-invalid="true"]', root);
        if (invalid) invalid.focus();
    };

    document.addEventListener("input", (event) => {
        const form = event.target.closest("[data-absence]");
        if (form) syncAbsence(form);
    });

    document.addEventListener("change", (event) => {
        const form = event.target.closest("[data-absence]");
        if (!form) return;
        syncDates(form, event.target);
        syncAbsence(form);
    });

    document.addEventListener("click", (event) => {
        if (narrow() && rail?.classList.contains("open") && !rail.contains(event.target) && !event.target.closest("#menu-toggle")) {
            setDrawer(false);
        }
        const link = event.target.closest("a[data-dialog]");
        if (link && event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey) {
            event.preventDefault();
            const url = new URL(link.getAttribute("href"), location.origin);
            const day = link.hasAttribute("data-selected-day") ? $("#selected-day") : null;
            if (day) url.searchParams.set("date", day.value);
            openDialog(url.pathname + url.search);
            return;
        }
        const closer = event.target.closest("[data-close]");
        if (closer && modal.contains(closer)) {
            event.preventDefault();
            modal.close();
        }
    });

    modal.addEventListener("click", (event) => {
        if (event.target === modal) modal.close();
    });

    modal.addEventListener("close", () => {
        setTimeout(() => {
            if (!modal.open) modalBody.replaceChildren();
        }, 400);
    });

    document.addEventListener("htmx:afterSwap", (event) => {
        if (event.detail.target !== modalBody) return;
        if (event.detail.xhr?.getResponseHeader("HX-Reswap") === "none") return;
        if (!modal.open) modal.showModal();
        prepare(modalBody);
    });

    document.addEventListener("htmx:afterSettle", syncDay);

    document.addEventListener("portal:saved", (event) => {
        const { message, close } = event.detail;
        if (close && modal.open) modal.close();
        if (message) toast(message);
        refresh();
    });

    document.addEventListener("htmx:responseError", () => toast("No se pudo completar la acción. Inténtalo de nuevo."));
    document.addEventListener("htmx:sendError", () => toast("Sin conexión con el servidor. Inténtalo de nuevo."));

    const tip = $("#tip");

    const hideTip = () => tip?.classList.remove("on");

    const showTip = (event, target) => {
        if (!tip) return;
        const title = document.createElement("b");
        title.textContent = target.dataset.tipTitle ?? "";
        tip.replaceChildren(title);
        for (const row of (target.dataset.tip ?? "").split("\n").filter(Boolean)) {
            const [tone, ...words] = row.split(" ");
            const line = document.createElement("div");
            const swatch = document.createElement("i");
            swatch.className = tone;
            line.append(swatch, words.join(" "));
            tip.append(line);
        }
        tip.classList.add("on");
        const left = Math.min(event.clientX + 14, innerWidth - tip.offsetWidth - 8);
        tip.style.setProperty("left", `${Math.max(8, left)}px`);
        tip.style.setProperty("top", `${Math.max(8, event.clientY - tip.offsetHeight - 12)}px`);
    };

    document.addEventListener("pointermove", (event) => {
        const target = event.target.closest?.("[data-tip]");
        if (target) showTip(event, target);
        else hideTip();
    });

    document.documentElement.addEventListener("pointerleave", hideTip);

    const selectPerson = (row) =>
        $$("tr[data-pick]").forEach((other) => other.setAttribute("aria-selected", String(other === row)));

    document.addEventListener("click", (event) => {
        const toggle = event.target.closest("[data-table-toggle]");
        if (toggle) {
            const card = toggle.closest(".card");
            const showing = card.classList.toggle("as-table");
            toggle.textContent = showing ? "Ver gráfica" : "Ver tabla";
            toggle.setAttribute("aria-pressed", String(showing));
            return;
        }
        const row = event.target.closest("tr[data-pick]");
        if (!row) return;
        if (event.target.closest("button")) selectPerson(row);
        else $("button", row)?.click();
    });

    prepare(document);
})();
