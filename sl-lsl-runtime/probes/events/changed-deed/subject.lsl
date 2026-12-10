// probe: events/changed-deed
// script: Subject
// order: 2
// drive: none
//
// The deeded object's root prim (see the Relay). It says on channel -7382
// that it is there (with its owner and its object's group, so that a reset
// after the deed shows) and answers "who" from -7381 with its key. Told
// "link <key>", it asks its owner for PERMISSION_CHANGE_LINKS, says what it
// got and links that prim to itself as its child. It says every `changed`
// event it gets with the owner it then has, and on "report" its owner, its
// group, its permissions, whom they are from and its object's last owner.
// Told "die", it deletes its object, so that the run need not clear away an
// object its owner no longer owns.
integer TO = -7381;
integer FROM = -7382;

key child;

key group()
{
    return llList2Key(llGetObjectDetails(llGetKey(), [OBJECT_GROUP]), 0);
}

default
{
    state_entry()
    {
        llListen(TO, "", NULL_KEY, "");
        llRegionSay(FROM, "hello A " + (string)llGetOwner() + " " + (string)group());
    }

    listen(integer channel, string name, key id, string message)
    {
        list words = llParseString2List(message, [" "], []);
        string kind = llList2String(words, 0);
        if (kind == "who")
        {
            llRegionSay(FROM, "key A " + (string)llGetKey());
        }
        else if (kind == "link")
        {
            child = llList2Key(words, 1);
            llRequestPermissions(llGetOwner(), PERMISSION_CHANGE_LINKS);
        }
        else if (kind == "report")
        {
            key last = llList2Key(llGetObjectDetails(llGetKey(), [OBJECT_LAST_OWNER_ID]), 0);
            llRegionSay(FROM, "state A " + (string)llGetOwner() + " " + (string)group() + " "
                + (string)llGetPermissions() + " " + (string)llGetPermissionsKey() + " "
                + (string)last);
        }
        else if (kind == "die")
        {
            llDie();
        }
    }

    run_time_permissions(integer perms)
    {
        llRegionSay(FROM, "perms A " + (string)perms);
        if (perms & PERMISSION_CHANGE_LINKS)
        {
            llCreateLink(child, TRUE);
        }
    }

    changed(integer change)
    {
        llRegionSay(FROM, "changed A " + (string)change + " " + (string)llGetOwner() + " "
            + (string)group());
    }
}
