// probe: events/changed-deed
// script: Relay
// prim: C
// order: 3
// distance: 4
// drive: answer, deed
// unordered: changed
//
// What the scripts of an object hear when their owner deeds it to a group.
// Prims A and B hold the Subject and the Child (see there); this prim, four
// metres east of prim A, stays the owner's and prints what they say on
// channel -7382, since what a group-owned object says to its owner reaches
// nobody. Once it has both keys it asks for PERMISSION_CHANGE_LINKS to be
// granted and has the Subject link prim B to prim A. Two seconds after the
// link it has both report (their owner, permissions and whom those are
// from), and two later asks for the deed: the runner sets the object to the
// census group, shares it with the group and deeds it. Fifteen seconds after
// it asked it has both report again, tells the Subject to delete the object
// and ends. Each `changed` is printed with the phase it came in (`link`,
// `before` the deed was asked for, `deed` after) and who the owner then was
// (`owner` the one this prim has, `group` the object's group, `none`, or
// `other`); a script that starts again prints `reset`.
string ID = "events/changed-deed";
integer TO = -7381;
integer FROM = -7382;

key owner;
key a;
key b;
// Which keys have come: 1 prim A's, 2 prim B's (an unset key is "", not
// NULL_KEY).
integer found;
// 0 finding the prims, 1 linking, 2 linked, 3 deed asked for.
integer phase;
integer ticks;

string q(string s)
{
    s = llDumpList2String(llParseStringKeepNulls(s, ["\\"], []), "\\\\");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\""], []), "\\\"");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\n"], []), "\\n");
    return "\"" + s + "\"";
}

emit(string rec, string fields)
{
    llOwnerSay("PROBE " + ID + " rec=" + rec + fields);
}

begin()
{
    emit("start", " region=" + q(llGetRegionName())
        + " channel=" + q(llGetEnv("sim_channel"))
        + " version=" + q(llGetEnv("sim_version")));
}

string names(integer bits)
{
    list NAMES = ["INVENTORY", "COLOR", "SHAPE", "SCALE", "TEXTURE", "LINK", "ALLOWED_DROP",
        "OWNER", "REGION", "TELEPORT", "REGION_START", "MEDIA", "RENDER_MATERIAL"];
    string out = "";
    integer i;
    for (i = 0; i < 13; ++i)
    {
        if (bits & (1 << i))
        {
            if (out != "")
            {
                out += "|";
            }
            out += llList2String(NAMES, i);
        }
    }
    integer rest = bits & ~0x1FFF;
    if (rest)
    {
        if (out != "")
        {
            out += "|";
        }
        out += (string)rest;
    }
    if (out == "")
    {
        out = "none";
    }
    return out;
}

// Who `k` is: this prim's owner, the group `g` the object is set to, nobody
// or somebody else.
string who(string k, string g)
{
    if (k == (string)owner)
    {
        return "owner";
    }
    if (k == "" || k == NULL_KEY)
    {
        return "none";
    }
    if (k == g)
    {
        return "group";
    }
    return "other";
}

string phase_name()
{
    if (phase == 3)
    {
        return "deed";
    }
    if (phase == 2)
    {
        return "before";
    }
    return "link";
}

default
{
    state_entry()
    {
        begin();
        owner = llGetOwner();
        llListen(FROM, "", NULL_KEY, "");
        llRegionSay(TO, "who");
        llSetTimerEvent(1.0);
    }

    listen(integer channel, string name, key id, string message)
    {
        if (id != a && id != b && llGetOwnerKey(id) != owner)
        {
            return;
        }
        list words = llParseString2List(message, [" "], []);
        string kind = llList2String(words, 0);
        string prim = llList2String(words, 1);
        if (kind == "key")
        {
            if (prim == "A")
            {
                a = id;
                found = found | 1;
            }
            else
            {
                b = id;
                found = found | 2;
            }
            if (phase == 0 && found == 3)
            {
                phase = 1;
                emit("waiting", " drive=answer grant=128");
                llRegionSay(TO, "link " + (string)b);
            }
        }
        else if (kind == "perms")
        {
            emit("permissions", " prim=A got=" + llList2String(words, 2));
        }
        else if (kind == "hello" && phase >= 2)
        {
            emit("reset", " prim=" + prim + " phase=" + phase_name() + " owner="
                + who(llList2String(words, 2), llList2String(words, 3)));
        }
        else if (kind == "changed")
        {
            integer bits = llList2Integer(words, 2);
            emit("changed", " prim=" + prim + " phase=" + phase_name() + " bits=" + names(bits)
                + " owner=" + who(llList2String(words, 3), llList2String(words, 4)));
            if (phase == 1 && prim == "A" && (bits & CHANGED_LINK))
            {
                phase = 2;
                ticks = 0;
            }
        }
        else if (kind == "state")
        {
            string g = llList2String(words, 3);
            string fields = " prim=" + prim + " phase=" + phase_name()
                + " owner=" + who(llList2String(words, 2), g)
                + " perms=" + llList2String(words, 4)
                + " perms_from=" + who(llList2String(words, 5), g);
            if (prim == "A")
            {
                fields += " last_owner=" + who(llList2String(words, 6), g);
            }
            emit("state", fields);
        }
    }

    timer()
    {
        if (phase == 0)
        {
            // The others may not have been listening yet.
            llRegionSay(TO, "who");
            return;
        }
        if (phase == 1)
        {
            return;
        }
        ++ticks;
        if (phase == 2)
        {
            if (ticks == 2)
            {
                llRegionSay(TO, "report");
            }
            else if (ticks == 4)
            {
                phase = 3;
                ticks = 0;
                emit("waiting", " drive=deed");
            }
            return;
        }
        if (ticks == 15)
        {
            llRegionSay(TO, "report");
        }
        else if (ticks == 17)
        {
            llRegionSay(TO, "die");
        }
        else if (ticks == 19)
        {
            llSetTimerEvent(0.0);
            emit("end", "");
        }
    }
}
