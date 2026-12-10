// probe: events/os-teleport-crossing
// script: Child
// prim: B
// order: 1
// distance: 2
// drive: none
//
// The teleported object's child prim, two metres east of prim A (see the
// Relay). It answers "who" from channel -7393 with its key and keeps every
// `changed`, `on_rez` and start of its script with the region it was in
// (`home` or `away`). Told "leg <how>" it forgets them; told "report <how>"
// it says them, then whether it still holds what it learnt at the link.
integer TO = -7393;
integer FROM = -7394;

string home;
// Set when the link is made: a script that starts again loses it.
integer armed;
list heard;

string where()
{
    if (llGetRegionName() == home)
    {
        return "home";
    }
    return "away";
}

// OpenSim's own position bit (32768) is left out, as the Mover leaves it.
note(string kind, integer bits)
{
    if (kind == "changed")
    {
        bits = bits & ~0x8000;
        if (!bits)
        {
            return;
        }
    }
    heard += [kind + " " + (string)bits + " " + where()];
}

default
{
    state_entry()
    {
        home = llGetRegionName();
        llListen(TO, "", NULL_KEY, "");
        list kept = llParseStringKeepNulls(llGetObjectDesc(), ["|"], []);
        if (llList2String(kept, 0) != "probe-ran")
        {
            llSetObjectDesc("probe-ran|" + home);
            return;
        }
        // Started again: the region it began in is what its description
        // kept.
        home = llList2String(kept, 1);
        // The starts over the border not yet said, which a start at home
        // wipes the list of.
        integer earlier = llList2Integer(kept, 2);
        if (where() == "away")
        {
            llSetObjectDesc("probe-ran|" + home + "|" + (string)(earlier + 1));
        }
        else
        {
            integer i;
            for (i = 0; i < earlier; ++i)
            {
                heard += ["reset 0 away"];
            }
            llSetObjectDesc("probe-ran|" + home + "|0");
        }
        note("reset", 0);
        llRegionSay(FROM, "hello B " + where());
    }

    on_rez(integer param)
    {
        note("on_rez", param);
    }

    listen(integer channel, string name, key id, string message)
    {
        list words = llParseString2List(message, [" "], []);
        string kind = llList2String(words, 0);
        if (kind == "who")
        {
            llRegionSay(FROM, "key B " + (string)llGetKey());
        }
        else if (kind == "leg")
        {
            heard = [];
        }
        else if (kind == "report")
        {
            string how = llList2String(words, 1);
            integer i;
            for (i = 0; i < llGetListLength(heard); ++i)
            {
                llRegionSay(FROM, "ev B " + how + " " + llList2String(heard, i));
            }
            llRegionSay(FROM, "end B " + how + " armed=" + (string)armed + " where=" + where());
            llSetObjectDesc("probe-ran|" + home + "|0");
        }
    }

    changed(integer change)
    {
        note("changed", change);
        if (change & CHANGED_LINK)
        {
            armed = 1;
        }
    }
}
