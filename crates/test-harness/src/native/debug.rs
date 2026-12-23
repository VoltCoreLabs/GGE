use super::checked;
use windows::{Win32::Graphics::Direct3D11::*, core::Interface};

// Owned-device D3D11 layer messages only; not a DXGI layer or live-object/leak report.
pub(super) struct Audit(ID3D11InfoQueue, u64);

impl Audit {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self, String> {
        let queue: ID3D11InfoQueue = checked("QueryInterface(ID3D11InfoQueue)", device.cast())?;
        let mut severities = [
            D3D11_MESSAGE_SEVERITY_CORRUPTION,
            D3D11_MESSAGE_SEVERITY_ERROR,
            D3D11_MESSAGE_SEVERITY_WARNING,
        ];
        let filter = D3D11_INFO_QUEUE_FILTER {
            AllowList: D3D11_INFO_QUEUE_FILTER_DESC {
                NumSeverities: severities.len() as u32,
                pSeverityList: severities.as_mut_ptr(),
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: non-null owned debug interface. The retrieval filter copies the severity
        // array during the call. Keep initial device messages; our filter does not drop storage.
        unsafe {
            queue.ClearStorageFilter();
            queue.ClearRetrievalFilter();
            checked(
                "AddRetrievalFilterEntries",
                queue.AddRetrievalFilterEntries(&filter),
            )?;
        }
        // SAFETY: count prior storage-filter denials that happened before we could configure the device.
        let before = unsafe { queue.GetNumMessagesDeniedByStorageFilter() };
        Ok(Self(queue, before))
    }

    pub(super) fn verify(&self) -> Result<u64, String> {
        // SAFETY: synchronous counter getters on this live private device's debug interface.
        let (bad, discarded, denied) = unsafe {
            (
                self.0.GetNumStoredMessagesAllowedByRetrievalFilter(),
                self.0.GetNumMessagesDiscardedByMessageCountLimit(),
                self.0.GetNumMessagesDeniedByStorageFilter(),
            )
        };
        if (bad, discarded) != (0, 0) || denied != self.1 {
            return Err(format!(
                "D3D11 debug queue: warning/error/corruption={bad} discarded={discarded} denied_total={denied} denied_at_start={}",
                self.1
            ));
        }
        Ok(self.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, native::create_device};
    use windows::core::s;

    #[test]
    #[ignore = "requires optional Windows Graphics Tools D3D11 debug layer"]
    fn deliberate_warning_is_caught() {
        let options = Options {
            warp: true,
            debug: true,
            ..Default::default()
        };
        let (device, _context, _) = create_device(&options).unwrap();
        let audit = Audit::new(&device).unwrap();
        audit.verify().unwrap();
        // SAFETY: test-only private queue and lifetime-static NUL-terminated narrow literal.
        unsafe {
            audit
                .0
                .AddApplicationMessage(
                    D3D11_MESSAGE_SEVERITY_WARNING,
                    s!("GGE synthetic test warning"),
                )
                .unwrap();
        }
        assert!(
            audit
                .verify()
                .unwrap_err()
                .contains("warning/error/corruption=1")
        );
    }
}
