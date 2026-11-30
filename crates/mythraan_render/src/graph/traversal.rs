use super::*;

impl Plan {
    pub(crate) fn encode_into<T, E>(
        &self,
        scratch: &mut [T],
        wrong_size: E,
        mut encode: impl FnMut(&Pass) -> Result<T, E>,
    ) -> Result<(), E> {
        if scratch.len() != self.passes.len() {
            return Err(wrong_size);
        }
        for (slot, pass) in scratch.iter_mut().zip(&self.passes) {
            *slot = encode(pass)?;
        }
        Ok(())
    }

    pub(crate) fn visit<E>(
        &self,
        mut encode: impl FnMut(usize, &Pass) -> Result<(), E>,
    ) -> Result<(), E> {
        for (index, pass) in self.passes.iter().enumerate() {
            encode(index, pass)?;
        }
        Ok(())
    }
}
