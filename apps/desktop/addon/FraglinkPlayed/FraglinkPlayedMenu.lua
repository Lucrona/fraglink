-- Fraglink /played menu: a Settings panel and a small movable window that show the
-- characters FraglinkPlayed.lua has recorded. Plain Blizzard templates only; no art of
-- its own, and no hooks into Blizzard's panel manager (no UISpecialFrames, HideUIPanel
-- or Settings.OpenToCategory), so it is safe on Retail and WoW: Forever alike.
-- Everything saved still comes from FraglinkPlayed.lua; this file only reads and
-- removes entries through the hooks that file puts on the shared namespace.

local _, ns = ...
ns = ns or {}

local VERSION = "1.1.3"
local UPLOAD_URL = "https://playfraglink.com/connect/wow"
local TAGLINE = "Track hours across 10,000+ games, WoW characters & leaderboards at playfraglink.com."
local STEP1 = "1. Log into each character once, then /reload or log out."
local STEP2 = "2. Upload SavedVariables\\FraglinkPlayed.lua at playfraglink.com/connect/wow"
local ROW_H = 20
local GOLD = "|cffd4a017"

local views = {}

local function refreshAll()
  for _, v in ipairs(views) do
    if v.panel and v.panel.IsShown and v.panel:IsShown() then v.refresh() end
  end
end

-- ---------------------------------------------------------------- popups

if StaticPopupDialogs then
  StaticPopupDialogs["FRAGLINKPLAYED_CLEAR_ALL"] = {
    text = "Clear all hours recorded by Fraglink /played on this PC?\n\nA character is recorded again the next time you log into it.",
    button1 = "Clear All Hours",
    button2 = CANCEL or "Cancel",
    OnAccept = function() if ns.ClearAllCharacters then ns.ClearAllCharacters() end end,
    timeout = 0,
    whileDead = 1,
    hideOnEscape = 1,
    preferredIndex = 3,
  }

  local function editBoxOf(dialog)
    if dialog.GetEditBox then return dialog:GetEditBox() end
    return dialog.editBox or dialog.EditBox
  end

  StaticPopupDialogs["FRAGLINKPLAYED_COPY_LINK"] = {
    text = "Press Ctrl+C to copy the upload link, then paste it into your browser:",
    button1 = CLOSE or "Close",
    hasEditBox = 1,
    editBoxWidth = 280,
    OnShow = function(self)
      local eb = editBoxOf(self)
      if eb then
        eb:SetText(UPLOAD_URL)
        eb:HighlightText()
        eb:SetFocus()
      end
    end,
    EditBoxOnTextChanged = function(self)
      if self:GetText() ~= UPLOAD_URL then
        self:SetText(UPLOAD_URL)
        self:HighlightText()
      end
    end,
    EditBoxOnEnterPressed = function(self) self:GetParent():Hide() end,
    EditBoxOnEscapePressed = function(self) self:GetParent():Hide() end,
    timeout = 0,
    whileDead = 1,
    hideOnEscape = 1,
    preferredIndex = 3,
  }
end

local function copyLink()
  if StaticPopup_Show and StaticPopupDialogs and StaticPopupDialogs["FRAGLINKPLAYED_COPY_LINK"] then
    StaticPopup_Show("FRAGLINKPLAYED_COPY_LINK")
  elseif DEFAULT_CHAT_FRAME then
    DEFAULT_CHAT_FRAME:AddMessage(GOLD .. "Fraglink|r: upload your save file at " .. UPLOAD_URL)
  end
end

local function confirmClear()
  if StaticPopup_Show and StaticPopupDialogs and StaticPopupDialogs["FRAGLINKPLAYED_CLEAR_ALL"] then
    StaticPopup_Show("FRAGLINKPLAYED_CLEAR_ALL")
  end
end

-- ---------------------------------------------------------------- content

local function classColor(class)
  local c = RAID_CLASS_COLORS and class and RAID_CLASS_COLORS[class]
  if c then return c.r, c.g, c.b end
  return 1, 1, 1
end

local function text(parent, font, justify)
  local fs = parent:CreateFontString(nil, "ARTWORK", font or "GameFontHighlight")
  fs:SetJustifyH(justify or "LEFT")
  return fs
end

-- Builds the whole menu inside "parent". titleInBar: the window's own title bar already
-- shows the name, so only the hint line is drawn at the top.
local function build(parent, titleInBar)
  local view = { panel = parent, rows = {} }

  local top = -14
  if not titleInBar then
    local title = text(parent, "GameFontNormalLarge")
    title:SetPoint("TOPLEFT", 16, -16)
    title:SetText("Fraglink /played")
    local ver = text(parent, "GameFontDisableSmall")
    ver:SetPoint("LEFT", title, "RIGHT", 8, -1)
    ver:SetText("v" .. VERSION)
    local hint = text(parent, "GameFontDisableSmall", "RIGHT")
    hint:SetPoint("TOPRIGHT", -16, -20)
    hint:SetText("/fragl  /fraglink  /fp")
    top = -52
  else
    local hint = text(parent, "GameFontDisableSmall", "LEFT")
    hint:SetPoint("TOPLEFT", 16, -10)
    hint:SetText("v" .. VERSION .. "   |   Open with /fragl, /fraglink or /fp")
    top = -36
  end

  local tag = text(parent, "GameFontNormalSmall")
  tag:SetPoint("TOPLEFT", 16, top)
  tag:SetPoint("TOPRIGHT", -16, top)
  tag:SetTextColor(0.78, 0.74, 0.68)
  tag:SetText(TAGLINE)

  local cb = CreateFrame("CheckButton", nil, parent, "UICheckButtonTemplate")
  cb:SetSize(26, 26)
  cb:SetPoint("TOPLEFT", 12, top - 30)
  local cbText = text(parent, "GameFontHighlight")
  cbText:SetPoint("LEFT", cb, "RIGHT", 4, 0)
  cbText:SetText("Show login chat message")
  cb:SetScript("OnClick", function(self)
    if ns.SetQuiet then ns.SetQuiet(not self:GetChecked()) end
  end)
  view.checkbox = cb

  local total = text(parent, "GameFontNormal")
  total:SetPoint("TOPLEFT", 16, top - 68)
  view.total = total

  -- column headers
  local hName = text(parent, "GameFontDisableSmall")
  hName:SetPoint("TOPLEFT", 20, top - 92)
  hName:SetText("Character")
  local hHours = text(parent, "GameFontDisableSmall", "RIGHT")
  hHours:SetPoint("TOPRIGHT", -52, top - 92)
  hHours:SetText("Hours")
  local hLevel = text(parent, "GameFontDisableSmall", "RIGHT")
  hLevel:SetPoint("TOPRIGHT", -132, top - 92)
  hLevel:SetText("Level")

  -- list
  local scroll
  local okScroll = pcall(function()
    scroll = CreateFrame("ScrollFrame", nil, parent, "UIPanelScrollFrameTemplate")
  end)
  if not okScroll or not scroll then scroll = CreateFrame("ScrollFrame", nil, parent) end
  scroll:SetPoint("TOPLEFT", 16, top - 108)
  scroll:SetPoint("BOTTOMRIGHT", -32, 112)
  local child = CreateFrame("Frame", nil, scroll)
  child:SetSize(300, 10)
  scroll:SetScrollChild(child)
  scroll:SetScript("OnSizeChanged", function(_, w)
    if w and w > 0 then child:SetWidth(w) end
  end)
  view.scroll, view.child = scroll, child

  local empty = text(parent, "GameFontDisable", "CENTER")
  empty:SetPoint("TOP", scroll, "TOP", 0, -24)
  empty:SetText("Nothing recorded yet. Log into a character to start.")
  view.empty = empty

  -- upload steps
  local s1 = text(parent, "GameFontHighlightSmall")
  s1:SetPoint("BOTTOMLEFT", 16, 80)
  s1:SetPoint("BOTTOMRIGHT", -16, 80)
  s1:SetTextColor(0.78, 0.74, 0.68)
  s1:SetText(STEP1)
  local s2 = text(parent, "GameFontHighlightSmall")
  s2:SetPoint("BOTTOMLEFT", 16, 62)
  s2:SetPoint("BOTTOMRIGHT", -16, 62)
  s2:SetTextColor(0.78, 0.74, 0.68)
  s2:SetText(STEP2)

  -- buttons
  local bRefresh = CreateFrame("Button", nil, parent, "UIPanelButtonTemplate")
  bRefresh:SetSize(130, 24)
  bRefresh:SetPoint("BOTTOMLEFT", 16, 16)
  bRefresh:SetText("Refresh /played")
  bRefresh:SetScript("OnClick", function() if ns.RequestRefresh then ns.RequestRefresh() end end)

  local bCopy = CreateFrame("Button", nil, parent, "UIPanelButtonTemplate")
  bCopy:SetSize(130, 24)
  bCopy:SetPoint("LEFT", bRefresh, "RIGHT", 8, 0)
  bCopy:SetText("Copy Upload Link")
  bCopy:SetScript("OnClick", copyLink)

  local bClear = CreateFrame("Button", nil, parent, "UIPanelButtonTemplate")
  bClear:SetSize(120, 24)
  bClear:SetPoint("BOTTOMRIGHT", -16, 16)
  bClear:SetText("Clear All Hours")
  bClear:SetScript("OnClick", confirmClear)
  view.buttons = { refresh = bRefresh, copy = bCopy, clear = bClear }

  local function row(i)
    local r = view.rows[i]
    if r then return r end
    r = CreateFrame("Frame", nil, child)
    r:SetHeight(ROW_H)
    r:SetPoint("TOPLEFT", 0, -(i - 1) * ROW_H)
    r:SetPoint("TOPRIGHT", 0, -(i - 1) * ROW_H)
    r.name = text(r, "GameFontNormal")
    r.name:SetPoint("LEFT", 4, 0)
    r.name:SetPoint("RIGHT", -150, 0)
    r.hours = text(r, "GameFontHighlight", "RIGHT")
    r.hours:SetPoint("RIGHT", -26, 0)
    r.level = text(r, "GameFontHighlight", "RIGHT")
    r.level:SetPoint("RIGHT", -106, 0)
    r.remove = CreateFrame("Button", nil, r, "UIPanelButtonTemplate")
    r.remove:SetSize(20, 18)
    r.remove:SetPoint("RIGHT", 0, 0)
    r.remove:SetText("×")
    r.remove:SetScript("OnClick", function() if r.key and ns.RemoveCharacter then ns.RemoveCharacter(r.key) end end)
    view.rows[i] = r
    return r
  end

  view.refresh = function()
    cb:SetChecked(not (ns.IsQuiet and ns.IsQuiet()))
    local list = ns.GetCharacters and ns.GetCharacters() or {}
    local seconds, count = 0, 0
    if ns.GetTotalSeconds then seconds, count = ns.GetTotalSeconds() end
    local fmt = ns.FormatHours or tostring
    view.total:SetText(string.format("Total: %s across %d character%s", fmt(seconds), count, count == 1 and "" or "s"))
    for i, c in ipairs(list) do
      local r = row(i)
      r.key = c.key
      r.name:SetText(c.display)
      r.name:SetTextColor(classColor(c.class))
      r.level:SetText(c.level > 0 and tostring(c.level) or "")
      r.hours:SetText(fmt(c.seconds))
      r:Show()
    end
    for i = #list + 1, #view.rows do
      view.rows[i].key = nil
      view.rows[i]:Hide()
    end
    child:SetHeight(math.max(#list * ROW_H, 1))
    if #list == 0 then empty:Show() else empty:Hide() end
    view.count = #list
  end

  parent:SetScript("OnShow", function() view.refresh() end)
  views[#views + 1] = view
  view.refresh()
  return view
end

if ns.RegisterListener then ns.RegisterListener(refreshAll) end

-- ---------------------------------------------------------------- Settings panel

local settingsPanel = CreateFrame("Frame", nil)
settingsPanel.name = "Fraglink /played"
ns.settingsView = build(settingsPanel, false)

if Settings and Settings.RegisterCanvasLayoutCategory and Settings.RegisterAddOnCategory then
  local ok, category = pcall(Settings.RegisterCanvasLayoutCategory, settingsPanel, settingsPanel.name)
  if ok and category then
    pcall(Settings.RegisterAddOnCategory, category)
    ns.settingsCategory = category
  end
elseif InterfaceOptions_AddCategory then
  pcall(InterfaceOptions_AddCategory, settingsPanel)
end

-- ---------------------------------------------------------------- standalone window

local window

local function makeWindow()
  local f
  local okTemplate = pcall(function()
    f = CreateFrame("Frame", "FraglinkPlayedWindow", UIParent, "BasicFrameTemplateWithInset")
  end)
  local inBar = okTemplate and f ~= nil
  local body
  if inBar then
    if f.TitleText then f.TitleText:SetText("Fraglink /played") end
    body = CreateFrame("Frame", nil, f)
    body:SetPoint("TOPLEFT", 4, -26)
    body:SetPoint("BOTTOMRIGHT", -4, 4)
  else
    f = CreateFrame("Frame", "FraglinkPlayedWindow", UIParent, "BackdropTemplate")
    if f.SetBackdrop then
      f:SetBackdrop({
        bgFile = "Interface\\DialogFrame\\UI-DialogBox-Background",
        edgeFile = "Interface\\DialogFrame\\UI-DialogBox-Border",
        tile = true, tileSize = 32, edgeSize = 32,
        insets = { left = 11, right = 12, top = 12, bottom = 11 },
      })
    end
    body = f
  end
  f:SetSize(520, 460)
  f:SetPoint("CENTER")
  f:SetFrameStrata("DIALOG")
  f:SetClampedToScreen(true)
  f:SetMovable(true)
  f:EnableMouse(true)
  f:RegisterForDrag("LeftButton")
  f:SetScript("OnDragStart", function(self) self:StartMoving() end)
  f:SetScript("OnDragStop", function(self) self:StopMovingOrSizing() end)
  -- Escape closes it without registering in UISpecialFrames: listen for the key while open.
  f:SetScript("OnKeyDown", function(self, key)
    if key == "ESCAPE" then
      if self.SetPropagateKeyboardInput then pcall(self.SetPropagateKeyboardInput, self, false) end
      self:Hide()
    elseif self.SetPropagateKeyboardInput then
      pcall(self.SetPropagateKeyboardInput, self, true)
    end
  end)
  f:HookScript("OnShow", function(self) self:EnableKeyboard(true) end)
  f:HookScript("OnHide", function(self) self:EnableKeyboard(false) end)
  f:EnableKeyboard(false)
  f:Hide()
  ns.windowView = build(body, inBar)
  if not inBar then
    local close = CreateFrame("Button", nil, f, "UIPanelCloseButton")
    close:SetPoint("TOPRIGHT", -4, -4)
    close:SetScript("OnClick", function() f:Hide() end)
  end
  return f
end

ns.ToggleWindow = function()
  if not window then window = makeWindow() end
  if window:IsShown() then window:Hide() else window:Show() end
end

ns.GetWindow = function() return window end

SLASH_FRAGLINKPLAYED1 = "/fragl"
SLASH_FRAGLINKPLAYED2 = "/fraglink"
SLASH_FRAGLINKPLAYED3 = "/fp"
SlashCmdList.FRAGLINKPLAYED = function() ns.ToggleWindow() end
